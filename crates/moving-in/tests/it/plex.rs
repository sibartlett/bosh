//! Moving in from a fake Plex, end to end (moving-in.md): signing in with
//! the PIN flow, choosing the server, the dry run's plan, a folder
//! answered, the move itself (a backup, a library made, people made with
//! Plex's limits, watch state found by file and by ids), the report, Undo's
//! backup, a catch-up, and the sign-in forgotten as the move ends; and the
//! library's care: collections and their rows, playlists, edits, pictures,
//! markers and DVR rules, brought once however often the move is made;
//! dates added, only ever earlier; and each Home user's plays, into
//! History.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use backups::{Backups, KeyPair};
use catalog::{NewLibrary, NewLocation};
use context::{Context, ManualClock, SeededRandom};
use moving_in::fake::{
    FakeAvatar, FakeCollection, FakePlay, FakePlaylist, FakePlex, FakeState, FakeTitle, MACHINE, SAM_PIN,
};
use moving_in::{Becomes, LibraryRequest, MoveStateName, MovingIn, PersonRequest, StartRequest};
use sqlx::Row;
use tokio::sync::Semaphore;
use uuid::Uuid;

pub(crate) struct Server {
    _dir: tempfile::TempDir,
    media: tempfile::TempDir,
    pub(crate) clock: Arc<ManualClock>,
    db: db::Db,
    pub(crate) jobs: jobs::Jobs,
    pub(crate) moving_in: MovingIn,
    limits: limits::ProfileLimits,
    catalog: catalog::Catalog,
    recordings: live::recordings::Recordings,
    context: Context,
    connections: integrations::Connections,
    pub(crate) account: Uuid,
    pub(crate) profile: Uuid,
    arrival: Uuid,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs.stop();
    }
}

fn title(section: &str, key: &str, kind: u8, name: &str, guid: &str, file: Option<(&str, i64)>) -> FakeTitle {
    FakeTitle {
        section: section.to_owned(),
        rating_key: key.to_owned(),
        kind,
        title: name.to_owned(),
        year: None,
        guids: vec![guid.to_owned()],
        show: None,
        season: None,
        episode: None,
        file: file.map(|(f, s)| (f.to_owned(), s)),
        ..FakeTitle::default()
    }
}

/// Plex: a Films library with Arrival (here already) and Dune (not), and a
/// TV library with an episode of Severance, whose folder isn't a library
/// here yet. Alex watched Arrival and is part way through the episode;
/// Robin rated Arrival; Sam watched it twice.
pub(crate) fn plex(fake: &FakePlex) {
    fake.add_section("1", "movie", "Films", "/plex/media/Films");
    fake.add_section("2", "show", "TV", "/plex/media/TV");
    fake.add_title(title(
        "1",
        "101",
        1,
        "Arrival",
        "tmdb://329865",
        Some(("/plex/media/Films/Arrival (2016)/Arrival (2016).mkv", 7)),
    ));
    fake.add_title(title(
        "1",
        "102",
        1,
        "Dune",
        "tmdb://438631",
        Some(("/plex/media/Films/Dune (2021)/Dune (2021).mkv", 4)),
    ));
    fake.add_title(title("2", "201", 2, "Severance", "tvdb://371980", None));
    fake.add_title(FakeTitle {
        show: Some("201".to_owned()),
        season: Some(1),
        episode: Some(1),
        ..title(
            "2",
            "202",
            4,
            "Good News About Hell",
            "tvdb://8573281",
            Some(("/plex/media/TV/Severance/Season 01/Severance - S01E01.mkv", 3)),
        )
    });
    fake.watched("1", "101", FakeState { views: 1, last_viewed: Some(1_790_000_000), ..FakeState::default() });
    fake.watched(
        "1",
        "202",
        FakeState { offset: Some(600_000), last_viewed: Some(1_790_000_100), ..FakeState::default() },
    );
    fake.watched("2", "101", FakeState { rating: Some(8.0), ..FakeState::default() });
    fake.watched("3", "101", FakeState { views: 2, last_viewed: Some(1_789_000_000), ..FakeState::default() });
}

pub(crate) async fn server(fake: &FakePlex) -> Server {
    server_with(fake, None).await
}

/// Scans held until the gate opens, so a test says when the files they
/// read are placed.
struct Hold {
    gate: Semaphore,
    /// A scan is held at the gate, or was.
    entered: AtomicBool,
}

/// The scanner's jobs, each held by a [`Hold`] first.
struct Held {
    scanner: Arc<scan::Scanner>,
    hold: Arc<Hold>,
}

impl jobs::Handler for Held {
    fn kind(&self) -> &'static str {
        scan::SCAN_LOCATION
    }

    fn claims(&self, subject: &str) -> Vec<jobs::Claim> {
        self.scanner.claims(subject)
    }

    fn run<'a>(&'a self, job: jobs::JobCx) -> jobs::BoxFuture<'a, Result<jobs::Done, jobs::JobError>> {
        Box::pin(async move {
            self.hold.entered.store(true, Ordering::SeqCst);
            let _open = self.hold.gate.acquire().await.unwrap();
            self.scanner.run(job).await
        })
    }
}

/// [`server`], its scans held by `held`, and `finding` telling `looked`
/// each time it has looked.
async fn server_with(fake: &FakePlex, held: Option<(Arc<Hold>, moving_in::OnLooked)>) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let films = media.path().join("Films/Arrival (2016)");
    std::fs::create_dir_all(&films).unwrap();
    std::fs::write(films.join("Arrival (2016).mkv"), b"arrival").unwrap();
    let season = media.path().join("TV/Severance/Season 01");
    std::fs::create_dir_all(&season).unwrap();
    std::fs::write(season.join("Severance - S01E01.mkv"), b"sev").unwrap();

    let db = db::migrated(&dir.path().join("bosh.db")).await;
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
    let catalog = catalog::Catalog::new(context.clone(), db.clone());
    let limits = limits::ProfileLimits::new(context.clone(), db.clone());
    let accounts = accounts::Accounts::new(context.clone(), db.clone());
    let code = accounts.setup_code().await.unwrap().unwrap();
    let device = accounts::Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
    let me = accounts.setup(&code, "Alex", "a strong password for alex", None, &device).await.unwrap().me;

    // Films is here already, with Arrival in it.
    let library = catalog
        .add_library(NewLibrary {
            name: "Films".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: media.path().join("Films").to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();
    let scanner = scan::Scanner::new(context.clone(), catalog.clone(), connections.clone());
    scanner.scan(library.locations[0].id, || false).await.unwrap();
    let arrival: Uuid =
        sqlx::query_scalar("SELECT id FROM works WHERE kind = 'movie'").fetch_one(db.read()).await.unwrap();

    // Home videos is here, and was never on Plex.
    let home_videos = media.path().join("Home videos");
    std::fs::create_dir_all(&home_videos).unwrap();
    catalog
        .add_library(NewLibrary {
            name: "Home videos".into(),
            kind: "movies".into(),
            language: "en".into(),
            country: "US".into(),
            locations: vec![NewLocation { connection, root: home_videos.to_str().unwrap().to_owned() }],
        })
        .await
        .unwrap();

    let keys = KeyPair::new([1; 32], [2; 32]);
    let backups = Backups::new(
        context.clone(),
        db.clone(),
        dir.path(),
        None,
        Some(keys),
        Arc::new(|| Box::pin(async { Ok(Vec::new()) })),
    );
    let moving_in = MovingIn::new(
        context.clone(),
        db.clone(),
        catalog.clone(),
        accounts.clone(),
        limits.clone(),
        backups.clone(),
        connections.clone(),
        fake.urls(),
    )
    .with_bases(vec![media.path().to_owned()]);
    let (moving_in, scans): (MovingIn, Arc<dyn jobs::Handler>) = match held {
        Some((hold, looked)) => (moving_in.on_looked(looked), Arc::new(Held { scanner, hold })),
        None => (moving_in, scanner),
    };
    let jobs = jobs::Jobs::builder(context.clone(), db.clone()).handler(moving_in.handler()).handler(scans).build();
    moving_in.set_jobs(jobs.clone());
    moving_in.set_blobs(metadata::Blobs::new(dir.path().join("blobs")));
    let live = live::Live::new(context.clone(), db.clone(), connections.clone());
    let tuning = live::tuning::Tuning::new(live, dir.path().join("cache/live"), None, live::tuning::Timings::default());
    let recordings = live::recordings::Recordings::new(
        tuning,
        catalog.clone(),
        None,
        None,
        dir.path().join("recordings"),
        live::recordings::RecordTimings::default(),
    );
    moving_in.set_recordings(recordings.clone());
    tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    Server {
        _dir: dir,
        media,
        clock,
        db,
        jobs,
        moving_in,
        limits,
        catalog,
        recordings,
        context,
        connections,
        account: me.account,
        profile: me.profile,
        arrival,
    }
}

impl Server {
    /// Waits for the move to reach `state`, moving the clock on so waits
    /// end.
    pub(crate) async fn until(&self, state: MoveStateName) -> moving_in::MoveState {
        for _ in 0..400 {
            let now = self.moving_in.state().await.unwrap();
            if now.state == state {
                return now;
            }
            self.clock.advance(Duration::from_secs(31));
            self.jobs.wake();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the move never got to {state:?}: {:?}", self.moving_in.state().await.unwrap());
    }

    /// Waits for the move to ask Plex for the path held
    /// ([`FakePlex::hold_path`]).
    async fn asked_held(&self, fake: &FakePlex) {
        for _ in 0..800 {
            if fake.path_waiting() > 0 {
                return;
            }
            self.clock.advance(Duration::from_secs(1));
            self.jobs.wake();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("never asked for the path held: {:?}", self.moving_in.state().await.unwrap());
    }

    /// Waits for run `id`'s job to end, a stopped one's.
    async fn job_ended(&self, id: Uuid) {
        for _ in 0..400 {
            if !self.jobs.is_running(moving_in::MOVE, Some(&id.to_string())) {
                return;
            }
            self.clock.advance(Duration::from_secs(31));
            self.jobs.wake();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the stopped job never ended");
    }

    pub(crate) async fn signed_in(&self, fake: &FakePlex) {
        // Past the budget's window, which a move just finished may have
        // spent: nothing else moves this clock while these ask Plex.
        self.clock.advance(Duration::from_secs(1));
        let started = self.moving_in.start_sign_in().await.unwrap();
        assert!(started.url.contains(&started.code), "the page names the code: {}", started.url);
        fake.allow();
        let state = self.moving_in.sign_in_state().await.unwrap();
        assert!(state.signed_in);
        assert_eq!(state.account.as_deref(), Some("Alex"));
        let servers = self.moving_in.servers().await.unwrap();
        assert_eq!(servers.len(), 1, "players aren't servers: {servers:?}");
        self.moving_in.choose_server(self.account, Some(MACHINE), None).await.unwrap();
    }

    pub(crate) async fn plan(&self) -> moving_in::Plan {
        for _ in 0..200 {
            let answer = self.moving_in.plan().await.unwrap();
            if let Some(plan) = answer.plan {
                return plan;
            }
            // Plex is asked at most so often, by the clock.
            self.clock.advance(Duration::from_secs(1));
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("the plan never came: {:?}", self.moving_in.plan().await);
    }

    async fn profile_named(&self, name: &str) -> Option<(Uuid, Uuid)> {
        sqlx::query("SELECT id, account_id FROM profiles WHERE name = ?1")
            .bind(name)
            .fetch_optional(self.db.read())
            .await
            .unwrap()
            .map(|r| (r.get(0), r.get(1)))
    }

    async fn has_pin(&self, profile: Uuid) -> bool {
        sqlx::query_scalar("SELECT pin_hash IS NOT NULL FROM profiles WHERE id = ?1")
            .bind(profile)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    async fn library_named(&self, name: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM libraries WHERE name = ?1")
            .bind(name)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// `profile`'s plays, oldest first: the work of each, and when it ended.
    async fn plays_of(&self, profile: Uuid) -> Vec<(Uuid, i64)> {
        sqlx::query_as("SELECT work_id, ended FROM history WHERE profile_id = ?1 ORDER BY ended")
            .bind(profile)
            .fetch_all(self.db.read())
            .await
            .unwrap()
    }

    async fn watched(&self, profile: Uuid, work: Uuid) -> Option<(bool, i64)> {
        sqlx::query("SELECT watched, times_watched FROM work_states WHERE profile_id = ?1 AND work_id = ?2")
            .bind(profile)
            .bind(work)
            .fetch_optional(self.db.read())
            .await
            .unwrap()
            .map(|r| (r.get(0), r.get(1)))
    }
}

/// A title whose file a scan places while the move looks for titles is
/// found: the scan still running as it began, it looks once more after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_placed_while_the_move_looks_is_found() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let hold = Arc::new(Hold { gate: Semaphore::new(0), entered: AtomicBool::new(false) });
    // The hook runs in the move's job, whose panics are retries: it says
    // how it went here instead. It holds the database, not the queue, which
    // holds the move and so the hook.
    let db: Arc<OnceLock<db::Db>> = Arc::new(OnceLock::new());
    let first = Arc::new(AtomicBool::new(true));
    let held = Arc::new(AtomicBool::new(false));
    let ended = Arc::new(AtomicBool::new(false));
    let problem: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
    let looked: moving_in::OnLooked = Arc::new({
        let (hold, db, first) = (hold.clone(), db.clone(), first.clone());
        let (held, ended, problem) = (held.clone(), ended.clone(), problem.clone());
        move || {
            let (hold, db, first) = (hold.clone(), db.clone(), first.clone());
            let (held, ended, problem) = (held.clone(), ended.clone(), problem.clone());
            Box::pin(async move {
                if !first.swap(false, Ordering::SeqCst) {
                    return;
                }
                // The first look is over, the TV library's scan held at the
                // gate: it reads and places the episode now, and ends. Both
                // waits together are well short of the 10 s `until` gives
                // the move.
                for _ in 0..80 {
                    if hold.entered.load(Ordering::SeqCst) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                held.store(hold.entered.load(Ordering::SeqCst), Ordering::SeqCst);
                hold.gate.add_permits(1);
                let Some(db) = db.get() else {
                    *problem.lock().unwrap() = Some("the database wasn't set".to_owned());
                    return;
                };
                for _ in 0..80 {
                    let scans: Result<i64, _> = sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE kind = ?1")
                        .bind(scan::SCAN_LOCATION)
                        .fetch_one(db.read())
                        .await;
                    let scans = match scans {
                        Ok(scans) => scans,
                        Err(err) => {
                            *problem.lock().unwrap() = Some(err.to_string());
                            return;
                        }
                    };
                    if scans == 0 {
                        ended.store(true, Ordering::SeqCst);
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
        }
    });
    let s = server_with(&fake, Some((hold, looked))).await;
    db.set(s.db.clone()).unwrap_or_else(|_| unreachable!());
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, StartRequest::default()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    assert_eq!(*problem.lock().unwrap(), None, "the jobs could be read");
    assert!(held.load(Ordering::SeqCst), "the scan was held through the first look");
    assert!(ended.load(Ordering::SeqCst), "the scan ended before the move went on");

    let episode_progress: Option<i64> =
        sqlx::query_scalar("SELECT position FROM progress p JOIN works w ON w.id = p.work_id WHERE p.profile_id = ?1 AND w.kind = 'episode'")
            .bind(s.profile)
            .fetch_optional(s.db.read())
            .await
            .unwrap();
    assert_eq!(episode_progress, Some(600_000), "the episode, placed as the move looked, is found");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_from_plex_brings_libraries_people_and_what_they_watched() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let owner_picture = profile_picture(10);
    let robin_picture = profile_picture(20);
    fake.add_picture("/users/uuid-alex/avatar", owner_picture.clone());
    fake.add_picture("/users/uuid-robin/avatar", robin_picture.clone());
    // Sam never chose one: Plex's initial-only picture.
    fake.redirect_avatar("uuid-sam", "/avatars/E5A00D/53/1");
    let s = server(&fake).await;
    let started = s.moving_in.start_sign_in().await.unwrap();
    assert!(!started.code.is_empty());
    assert!(!s.moving_in.sign_in_state().await.unwrap().signed_in, "not allowed yet");
    s.signed_in(&fake).await;

    // The dry run: what's there, and who, writing nothing.
    let plan = s.plan().await;
    assert_eq!(plan.libraries.len(), 2);
    let films = plan.libraries.iter().find(|l| l.section == "1").unwrap();
    assert!(films.into.is_some(), "Films is here already: {films:?}");
    let tv = plan.libraries.iter().find(|l| l.section == "2").unwrap();
    assert!(tv.into.is_none(), "TV isn't: {tv:?}");
    assert_eq!(plan.people.len(), 3, "the Home's three: {:?}", plan.people);
    let robin = plan.people.iter().find(|p| p.name == "Robin").unwrap();
    assert_eq!(robin.kind, moving_in::PersonKind::Managed);
    assert_eq!(robin.limits.age, Some(5), "Plex's little kid: {:?}", robin.limits);
    assert_eq!(robin.limits.hidden, vec!["Horror".to_owned()]);
    let sam = plan.people.iter().find(|p| p.name == "Sam").unwrap();
    assert!(sam.protected && sam.can_be_account);
    let alex = plan.people.iter().find(|p| p.kind == moving_in::PersonKind::You).unwrap();
    assert!(!alex.protected, "the owner's Plex profile has no PIN");
    assert_eq!(plan.friends, 1, "Pat");
    let profiles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profiles").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(profiles, 1, "the dry run writes nothing");

    // Where this server sees TV's folder, when it wasn't found by itself.
    if tv.folders.iter().any(|f| f.path.is_none()) {
        let here = s.media.path().join("TV");
        let check = s.moving_in.check_folder("/plex/media/TV", here.to_str().unwrap()).await.unwrap();
        assert!(check.found, "{check:?}");
    }

    // A wrong PIN is refused before anything starts.
    let wrong = StartRequest {
        people: vec![PersonRequest {
            plex_user: sam.plex_user.clone(),
            becomes: Becomes::Account,
            profile: None,
            pin: Some("0000".to_owned()),
        }],
        ..StartRequest::default()
    };
    assert!(s.moving_in.start(s.account, s.profile, wrong).await.is_err());

    let request = StartRequest {
        people: vec![PersonRequest {
            plex_user: sam.plex_user.clone(),
            becomes: Becomes::Account,
            profile: None,
            pin: Some(SAM_PIN.to_owned()),
        }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    let done = s.until(MoveStateName::Finished).await;
    // The tables it filled are measured again (ops.md#the-databases-statistics).
    let statistics: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = ?1 AND class = ?2")
        .bind(jobs::statistics::STATISTICS)
        .bind(jobs::Class::Upkeep.number())
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(statistics, 1, "the database's statistics are queued as the move ends");

    // Undo restores the backup made first.
    let undo = done.undo.expect("Undo's backup");
    assert_eq!(undo.kind, "before_moving_in");
    assert!(!done.signed_in, "the sign-in is forgotten as the move ends");

    // Alex's own watch state, found by file.
    assert_eq!(s.watched(s.profile, s.arrival).await, Some((true, 1)));
    let episode_progress: Option<i64> =
        sqlx::query_scalar("SELECT position FROM progress p JOIN works w ON w.id = p.work_id WHERE p.profile_id = ?1 AND w.kind = 'episode'")
            .bind(s.profile)
            .fetch_optional(s.db.read())
            .await
            .unwrap();
    assert_eq!(episode_progress, Some(600_000), "the episode in a library the move made");

    // Robin: a profile of Alex's, with Plex's limits and her rating.
    let (robin, robin_account) = s.profile_named("Robin").await.expect("Robin's profile");
    assert_eq!(robin_account, s.account);
    let rating: Option<i64> =
        sqlx::query_scalar("SELECT rating FROM work_states WHERE profile_id = ?1 AND work_id = ?2")
            .bind(robin)
            .bind(s.arrival)
            .fetch_optional(s.db.read())
            .await
            .unwrap()
            .flatten();
    assert_eq!(rating, Some(8));
    // Plex shared every library with Robin: here, every library brought,
    // and not Home videos, which never was on Plex.
    let mut brought = vec![s.library_named("Films").await, s.library_named("TV").await];
    brought.sort();
    let robins = s.limits.get(robin).await.unwrap().expect("Robin's limits");
    assert_eq!(robins.libraries, Some(brought), "{robins:?}");
    assert!(!robins.libraries.unwrap().contains(&s.library_named("Home videos").await));
    let report = s.moving_in.report().await.unwrap().expect("the report");
    let people = report["people"].as_array().unwrap();
    let person = |name: &str| people.iter().find(|p| p["name"] == name).unwrap().clone();
    assert!(person("Robin")["not_kept"].as_array().unwrap().iter().any(|n| n == "only_libraries_brought"));
    assert!(person("Robin").get("pin").is_none(), "Robin has no Plex PIN");

    // Sam: an account of their own, with what they watched. It signs in
    // with a password, so it takes no 4-digit Plex PIN.
    let (sam_profile, sam_account) = s.profile_named("Sam").await.expect("Sam's account");
    assert_ne!(sam_account, s.account);
    assert_eq!(s.watched(sam_profile, s.arrival).await, Some((true, 2)));
    assert!(!s.has_pin(sam_profile).await, "an account's own profile takes no Plex PIN");
    assert_eq!(person("Sam")["pin"], "not_this_profile");

    let saved_picture = async |profile| {
        sqlx::query_as::<_, (Vec<u8>, String)>("SELECT bytes, content_type FROM profile_pictures WHERE profile_id = ?1")
            .bind(profile)
            .fetch_optional(s.db.read())
            .await
            .unwrap()
    };
    for (profile, bytes) in [(s.profile, owner_picture), (robin, robin_picture.clone())] {
        assert_eq!(saved_picture(profile).await, Some((bytes, "image/png".to_owned())));
    }
    assert_eq!(saved_picture(sam_profile).await, None, "an initial-only picture isn't brought");
    assert!(!person("Sam")["not_kept"].to_string().contains("picture"), "nor said to be left behind");

    // The report: Dune's file isn't here, and says so.
    let report = s.moving_in.report().await.unwrap().expect("the report");
    let text = report.to_string();
    assert!(text.contains("Dune") && text.contains("file_not_here"), "{text}");
    for secret in ["tv-1", "srv-1", "tv-3", "srv-3", SAM_PIN] {
        assert!(!text.contains(secret), "the report holds no token or PIN");
    }

    // Move in again: a catch-up, with its own backup, bringing nothing twice.
    // A picture changed on Plex since stays as brought; one taken off here
    // since stays off.
    fake.add_picture("/users/uuid-robin/avatar", profile_picture(40));
    let sam_picture = profile_picture(30);
    fake.add_picture("/users/uuid-sam/avatar", sam_picture.clone());
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM profile_pictures WHERE profile_id = ?1").bind(s.profile).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    let again = s.until(MoveStateName::Finished).await;
    assert_eq!(again.undo.unwrap().kind, "before_catching_up");
    assert_eq!(s.watched(s.profile, s.arrival).await, Some((true, 1)), "not counted twice");
    let profiles: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profiles").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(profiles, 3, "Alex, Robin and Sam, found again");
    assert_eq!(saved_picture(robin).await, Some((robin_picture, "image/png".to_owned())));
    assert_eq!(saved_picture(s.profile).await, None, "a picture taken off here isn't brought again");
    assert_eq!(saved_picture(sam_profile).await, Some((sam_picture, "image/png".to_owned())), "chosen on Plex since");

    // Undo: the database restored is as the catch-up's backup began, the
    // run in it at the backup, with its job queued, and the restore noted
    // in it. It doesn't start over.
    let run = again.run.unwrap().id;
    s.clock.advance(Duration::from_secs(60));
    let mut tx = s.db.write().await.unwrap();
    // The restore notes the backup it came from, made as the run began
    // its backup; it made none of its own first (as at setup, or by hand).
    sqlx::query(
        "INSERT INTO restored_backups (made, kind) SELECT started, 'before_catching_up' FROM moving_in_runs WHERE id = ?1",
    )
    .bind(run)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE moving_in_runs SET state = 'running', step = 'backup', backup = NULL, report = NULL, ended = NULL,
             progress = json_set(progress, '$.backing_up', started) WHERE id = ?1",
    )
    .bind(run)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.jobs.queue(moving_in::MOVE, &run.to_string(), jobs::Class::Upkeep, true).await.unwrap();
    let undone = s.until(MoveStateName::Stopped).await;
    assert!(!undone.signed_in, "the sign-in is forgotten as the move stops");
    assert_eq!(undone.run.unwrap().why.as_deref(), Some("undone"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_catch_up_brings_a_library_left_out_before() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let plan = s.plan().await;
    // "Check with Plex": a wrong PIN, and the right one, before anything starts.
    let sam = plan.people.iter().find(|p| p.name == "Sam").unwrap();
    assert!(s.moving_in.check_pin(&sam.plex_user, "0000").await.is_err(), "Plex says it's wrong");
    assert!(s.moving_in.check_pin(&sam.plex_user, "12").await.is_err(), "not a PIN");
    assert!(s.moving_in.check_pin("nobody", SAM_PIN).await.is_err(), "not one of the Home's");
    s.moving_in.check_pin(&sam.plex_user, SAM_PIN).await.unwrap();
    let left_out = StartRequest {
        libraries: vec![LibraryRequest { section: "2".into(), bring: false, into: None, new: false, name: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, left_out).await.unwrap();
    let done = s.until(MoveStateName::Finished).await;
    assert_eq!(done.run.unwrap().server_id, MACHINE, "a catch-up chooses it again by this");
    let tv: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM libraries WHERE name = 'TV'").fetch_optional(s.db.read()).await.unwrap();
    assert!(tv.is_none(), "TV was left out");

    // Move in again, with TV chosen now: merged with the earlier choices.
    s.signed_in(&fake).await;
    let plan = s.plan().await;
    let tv = plan.libraries.iter().find(|l| l.section == "2").unwrap();
    if tv.folders.iter().any(|f| f.path.is_none()) {
        let here = s.media.path().join("TV");
        assert!(s.moving_in.check_folder("/plex/media/TV", here.to_str().unwrap()).await.unwrap().found);
    }
    let unknown = StartRequest {
        again: true,
        libraries: vec![LibraryRequest { section: "9".into(), bring: true, into: None, new: false, name: None }],
        ..StartRequest::default()
    };
    assert!(s.moving_in.start(s.account, s.profile, unknown).await.is_err(), "not one of Plex's libraries");
    let again = StartRequest {
        again: true,
        libraries: vec![LibraryRequest { section: "2".into(), bring: true, into: None, new: false, name: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, again).await.unwrap();
    let caught_up = s.until(MoveStateName::Finished).await;
    assert_eq!(caught_up.run.unwrap().kind, "catch_up");
    s.library_named("TV").await;
}

/// A Home user's rating filter is an age limit (moving-in.md#people-and-limits):
/// the oldest rating it allows, not a child's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rating_filter_becomes_the_age_it_allows() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.set_filters("3", "contentRating=G%2CPG%2CPG-13", "contentRating=G%2CPG%2CPG-13");
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let plan = s.plan().await;
    let sam = plan.people.iter().find(|p| p.name == "Sam").unwrap();
    assert_eq!(sam.limits.age, Some(13), "up to PG-13: {:?}", sam.limits);
    assert!(sam.limits.not_kept.is_empty(), "kept exactly: {:?}", sam.limits.not_kept);
}

/// A label shown beside ratings (moving-in.md#people-and-limits): Plex
/// showed what the ratings allow, or what has the label, so the profile
/// shows the label as well as the rest, not only it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_label_beside_ratings_shows_as_well_as_the_rest() {
    let fake = FakePlex::start().await;
    plex(&fake);
    // A Home user's filters from a real Plex.
    fake.set_filters(
        "2",
        "contentRating=03%2C04%2C05%2C06%2C07%2C08|label=Override%3A%20Kids&label!=Override%3A%20Adult",
        "contentRating=02%2C03%2C04%2C05%2C06%2C07%2C08|label=Override%3A%20Kids&label!=Override%3A%20Adult",
    );
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let plan = s.plan().await;
    let robin = plan.people.iter().find(|p| p.name == "Robin").unwrap();
    assert_eq!(robin.limits.show, limits::ShowMode::AsWell, "{:?}", robin.limits);
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "2".into(), becomes: Becomes::Profile, profile: None, pin: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let (profile, _) = s.profile_named("Robin").await.expect("Robin's profile");
    let limits = s.limits.get(profile).await.unwrap().expect("Robin's limits");
    // The filters allow up to 8; Robin's Little kid preset, lower, wins.
    assert_eq!(limits.age, Some(limits::AgeLimit::Age { age: 5 }), "{limits:?}");
    assert_eq!(limits.shown, ["Override: Kids"]);
    assert_eq!(limits.show, limits::ShowMode::AsWell);
    assert_eq!(limits.hidden, ["Override: Adult"]);
    assert!(!limits.unrated, "Plex showed no unrated title but a labeled one");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_waits_for_plex_and_for_a_sign_in() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let planning = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    planning.start_sign_in().await.unwrap();
    fake.set_down(true);
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;

    // As after a restart: the sign-in's forgotten, and the move waits for one.
    s.moving_in.forget();
    s.until(MoveStateName::NeedsSignIn).await;
    fake.set_down(false);
    // A window opened before the move belongs to the planning tab.
    s.clock.advance(Duration::from_secs(1));
    assert!(planning.sign_in_state().await.unwrap().signed_in);
    assert!(planning.sign_in_state().await.unwrap().signed_in);
    assert!(!s.moving_in.state().await.unwrap().signed_in);

    let resume = s.moving_in.for_tab(s.account, Uuid::from_u128(2));
    resume.start_sign_in().await.unwrap();
    assert!(resume.sign_in_state().await.unwrap().signed_in);
    // Asked again, as when the first answer was lost: the move has it.
    assert!(resume.sign_in_state().await.unwrap().signed_in);
    assert!(planning.sign_in_state().await.unwrap().signed_in);
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.watched(s.profile, s.arrival).await, Some((true, 1)));
    assert!(s.profile_named("Sam").await.is_none(), "Sam was left out");
    // What it read goes just after it reads as finished.
    let left = || s.count("SELECT (SELECT COUNT(*) FROM moving_in_titles) + (SELECT COUNT(*) FROM moving_in_states)");
    for _ in 0..200 {
        if left().await == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(left().await, 0);

    // Left, as when clearing it failed, it goes at the next start.
    let run = s.moving_in.state().await.unwrap().run.unwrap().id;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO moving_in_titles (run_id, rating_key, section, kind, title) VALUES (?1, '1', '1', 'movie', 'x')",
    )
    .bind(run)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.moving_in.recover().await.unwrap();
    assert_eq!(s.count("SELECT COUNT(*) FROM moving_in_titles").await, 0);
}

/// A protected Home user's PIN (moving-in.md#people-and-limits): one not
/// typed leaves their profile without one; typed again as a stopped move
/// is picked up, it's checked by Plex and kept, and their history comes,
/// without choosing anything else again; a catch-up, which forgets it,
/// leaves their history behind saying why, and the PIN their profile has
/// stays when it's typed again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pin_is_kept_only_where_the_profile_has_none() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    let sam = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::Profile, profile: None, pin: None }],
        ..StartRequest::default()
    };
    let id = s.moving_in.start(s.account, s.profile, sam).await.unwrap();
    let waiting = s.until(MoveStateName::WaitingForPlex).await;
    let person = |progress: &moving_in::Progress| progress.people.iter().find(|p| p.plex_user == "3").unwrap().clone();
    assert_eq!(person(&waiting.run.unwrap().progress).pin, Some(moving_in::PinOutcome::NotTyped));
    let (sam_profile, sam_account) = s.profile_named("Sam").await.expect("Sam's profile");
    assert_eq!(sam_account, s.account);
    assert!(!s.has_pin(sam_profile).await);
    s.moving_in.stop_run(id).await.unwrap();
    assert!(!s.until(MoveStateName::Stopped).await.signed_in, "the sign-in is forgotten as the move stops");
    fake.set_down(false);
    // Plex was asked less often while it was down.
    s.clock.advance(Duration::from_secs(600));

    // Picked up with Sam's PIN typed again, and nothing else.
    let pin_again = |pin: &str| StartRequest {
        again: true,
        people: vec![PersonRequest {
            plex_user: "3".into(),
            becomes: Becomes::LeaveOut,
            profile: None,
            pin: Some(pin.to_owned()),
        }],
        ..StartRequest::default()
    };
    let signed_out = s.moving_in.start(s.account, s.profile, pin_again(SAM_PIN)).await;
    assert!(matches!(signed_out, Err(moving_in::MoveError::SignedOut)), "Plex checks it: {signed_out:?}");
    s.signed_in(&fake).await;
    assert!(s.moving_in.start(s.account, s.profile, pin_again("0000")).await.is_err(), "a wrong PIN");
    assert_eq!(s.moving_in.start(s.account, s.profile, pin_again(SAM_PIN)).await.unwrap(), id);
    let picked_up = s.until(MoveStateName::Finished).await;
    let first = person(&picked_up.run.unwrap().progress);
    assert_eq!(first.pin, Some(moving_in::PinOutcome::Kept), "{first:?}");
    assert_eq!(first.becomes, Some(Becomes::Profile), "the other choices as they were");
    assert!(first.why.is_none(), "{first:?}");
    assert!(s.has_pin(sam_profile).await);
    assert_eq!(s.watched(sam_profile, s.arrival).await, Some((true, 2)), "Sam's history came");

    // A catch-up forgets PINs: Plex asks for Sam's, and the report says so.
    s.signed_in(&fake).await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    let caught_up = s.until(MoveStateName::Finished).await.run.unwrap();
    assert_eq!(caught_up.kind, "catch_up");
    let second = person(&caught_up.progress);
    assert_eq!(second.why.as_deref(), Some("needs_pin"), "{second:?}");
    assert_eq!(second.pin, Some(moving_in::PinOutcome::HadOne));

    // Typed again for another: the PIN Sam's profile has stays.
    s.signed_in(&fake).await;
    s.moving_in.start(s.account, s.profile, pin_again(SAM_PIN)).await.unwrap();
    let third = person(&s.until(MoveStateName::Finished).await.run.unwrap().progress);
    assert_eq!(third.pin, Some(moving_in::PinOutcome::HadOne));
    assert!(third.why.is_none(), "{third:?}");
}

/// The server's history (moving-in.md#watch-state-and-history): each Home
/// user's plays come into History as their profile's, with when and on
/// which device; a friend's don't, nor those older than History keeps; a
/// play of a title not found here (Dune, and one no longer on Plex) is
/// counted as not found; and moving in again brings none twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_brings_each_home_users_plays_once() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let play = |id: i64, account: i64, rating_key: &str, section: &str, viewed_at: i64, device: i64| FakePlay {
        id,
        account,
        rating_key: rating_key.to_owned(),
        section: section.to_owned(),
        viewed_at,
        device,
    };
    // Alex: Arrival on the TV, the episode on a phone Plex gives no name.
    fake.add_play(play(11, 1, "101", "1", 1_790_000_000, 1));
    fake.add_play(play(12, 1, "202", "2", 1_790_000_100, 2));
    // Dune, whose file isn't here, and a film since removed from Plex.
    fake.add_play(play(13, 1, "102", "1", 1_790_000_200, 1));
    fake.add_play(play(14, 1, "199", "1", 1_790_000_300, 1));
    // Older than a year, which History keeps by default.
    fake.add_play(play(15, 1, "101", "1", 1_700_000_000, 1));
    // Robin once, Sam twice; Pat, a friend, once.
    fake.add_play(play(21, 2, "101", "1", 1_791_000_000, 1));
    fake.add_play(play(31, 3, "101", "1", 1_788_000_000, 1));
    fake.add_play(play(32, 3, "101", "1", 1_789_000_000, 2));
    fake.add_play(play(41, 4, "101", "1", 1_791_500_000, 1));
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let plan = s.plan().await;
    let tv = plan.libraries.iter().find(|l| l.section == "2").unwrap();
    if tv.folders.iter().any(|f| f.path.is_none()) {
        let here = s.media.path().join("TV");
        assert!(s.moving_in.check_folder("/plex/media/TV", here.to_str().unwrap()).await.unwrap().found);
    }
    let request = StartRequest {
        people: vec![PersonRequest {
            plex_user: "3".into(),
            becomes: Becomes::Account,
            profile: None,
            pin: Some(SAM_PIN.to_owned()),
        }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    s.until(MoveStateName::Finished).await;

    let (robin, _) = s.profile_named("Robin").await.unwrap();
    let (sam, _) = s.profile_named("Sam").await.unwrap();
    let plays = |profile: Uuid| {
        let db = s.db.clone();
        async move {
            sqlx::query(
                "SELECT h.work_id, h.device, h.device_kind, h.app, h.ended, h.finished, h.library_id, h.plex_play
                 FROM history h WHERE h.profile_id = ?1 ORDER BY h.ended",
            )
            .bind(profile)
            .fetch_all(db.read())
            .await
            .unwrap()
            .into_iter()
            .map(|r| {
                (
                    r.get::<Uuid, _>(0),
                    r.get::<String, _>(1),
                    r.get::<String, _>(2),
                    r.get::<String, _>(3),
                    r.get::<i64, _>(4),
                    r.get::<bool, _>(5),
                    r.get::<Option<Uuid>, _>(6),
                    r.get::<String, _>(7),
                )
            })
            .collect::<Vec<_>>()
        }
    };
    let alex = plays(s.profile).await;
    assert_eq!(alex.len(), 2, "Arrival and the episode, not Dune, nor the old one: {alex:?}");
    let films = s.library_named("Films").await;
    let tv = s.library_named("TV").await;
    assert_eq!(alex[0].0, s.arrival);
    assert_eq!(
        (alex[0].1.as_str(), alex[0].2.as_str(), alex[0].3.as_str()),
        ("Living Room TV", "plex", "Plex"),
        "on the device Plex named"
    );
    assert_eq!(alex[0].4, 1_790_000_000_000, "when it was watched");
    assert!(alex[0].5, "a play Plex kept is one watched");
    assert_eq!(alex[0].6, Some(films));
    assert_eq!(alex[0].7, format!("{MACHINE}:11"));
    assert_eq!(alex[1].1, "iOS", "a device without a name, by its platform");
    assert_eq!(alex[1].6, Some(tv), "the episode, in the library the move made");
    let robins = plays(robin).await;
    assert_eq!(robins.len(), 1, "{robins:?}");
    assert_eq!(robins[0].0, s.arrival);
    let sams = plays(sam).await;
    assert_eq!(sams.iter().map(|p| p.4).collect::<Vec<_>>(), vec![1_788_000_000_000, 1_789_000_000_000]);
    let all: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM history").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(all, 5, "Pat's play, a friend's, stays behind");

    let report = s.moving_in.report().await.unwrap().expect("the report");
    let people = report["people"].as_array().unwrap();
    let person = |name: &str| people.iter().find(|p| p["name"] == name).unwrap().clone();
    assert_eq!((person("Alex")["plays"].as_u64(), person("Alex")["plays_not_found"].as_u64()), (Some(2), Some(2)));
    assert_eq!(person("Sam")["plays"], 2);
    assert_eq!(person("Robin")["plays"], 2 - 1);
    assert!(fake.requests().iter().all(|r| !r.contains("accountID=4")), "friends aren't asked for");

    // Moving in again brings none twice, and counts them as brought.
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    let again = s.until(MoveStateName::Finished).await.run.unwrap();
    assert_eq!(again.kind, "catch_up");
    let all: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM history").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(all, 5, "not brought twice");
    let alex_again = again.progress.people.iter().find(|p| p.name == "Alex").unwrap();
    assert_eq!((alex_again.plays, alex_again.plays_not_found), (2, 2));
}

/// Plex refusing its history (a 403) leaves the plays behind, saying so,
/// and the move goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plays_plex_refuses_stay_behind_and_the_move_goes_on() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.add_play(FakePlay {
        id: 11,
        account: 1,
        rating_key: "101".into(),
        section: "1".into(),
        viewed_at: 1_790_000_000,
        device: 1,
    });
    fake.refuse_history();
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let sam = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        libraries: vec![LibraryRequest { section: "2".into(), bring: false, into: None, new: false, name: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, sam).await.unwrap();
    let done = s.until(MoveStateName::Finished).await.run.unwrap();
    let alex = done.progress.people.iter().find(|p| p.name == "Alex").unwrap();
    assert!(alex.not_kept.iter().any(|n| n == "plays_unread"), "{alex:?}");
    assert_eq!(alex.plays, 0);
    assert_eq!(s.watched(s.profile, s.arrival).await, Some((true, 1)), "the rest came");
}

/// A small picture, as Plex serves an uploaded one,
/// stored on its side: its EXIF turns it to 4 by 6.
fn picture() -> Vec<u8> {
    use image::ImageEncoder as _;

    let mut bytes = Vec::new();
    let mut encoder = image::codecs::png::PngEncoder::new(&mut bytes);
    let turned = b"MM\0\x2A\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    encoder.set_exif_metadata(turned.to_vec()).unwrap();
    encoder.write_image(&[0; 6 * 4 * 3], 6, 4, image::ExtendedColorType::Rgb8).unwrap();
    bytes
}

fn profile_picture(shade: u8) -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(4, 6, image::Rgb([shade; 3])).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

/// What the household did to its library on Plex: collections (one kept by
/// a tool, a smart one that translates and one that doesn't) and the rows
/// they're on, Alex's and Robin's playlists, Arrival's edits, labels,
/// poster and markers, Severance's logo and its season's background, and
/// two DVR rules, one on a channel this server doesn't have.
fn care(fake: &FakePlex) {
    fake.set_extra(
        "101",
        serde_json::json!({
            "Field": [
                { "name": "summary", "locked": true }, { "name": "contentRating", "locked": true },
                { "name": "thumb", "locked": true }, { "name": "studio", "locked": true },
            ],
            "summary": "Edited on Plex", "contentRating": "gb/12A", "studio": "Ours",
            "thumb": "/library/metadata/101/thumb/9",
            "Label": [{ "id": 41, "tag": "Kids" }],
            "Genre": [{ "id": 31, "tag": "Science Fiction" }],
            "Marker": [
                { "type": "intro", "startTimeOffset": 0, "endTimeOffset": 30000 },
                { "type": "credits", "startTimeOffset": 6_000_000, "endTimeOffset": 6_500_000 },
                { "type": "commercial", "startTimeOffset": 100_000, "endTimeOffset": 200_000 },
            ],
        }),
    );
    fake.set_extra(
        "201",
        serde_json::json!({
            "Field": [{ "name": "clearLogo", "locked": true }],
            "Image": [{ "type": "clearLogo", "url": "/library/metadata/201/clearLogo/3" }],
        }),
    );
    fake.add_title(FakeTitle {
        show: Some("201".to_owned()),
        parent: Some("201".to_owned()),
        extra: serde_json::json!({ "Field": [{ "name": "art", "locked": true }], "art": "/library/metadata/203/art/4" }),
        ..title("2", "203", 3, "Season 1", "tvdb://1", None)
    });
    fake.set_extra(
        "202",
        serde_json::json!({
            "parentRatingKey": "203",
            "Marker": [{ "type": "intro", "startTimeOffset": 5000, "endTimeOffset": 60000 }],
        }),
    );
    for path in [
        "/library/metadata/101/thumb/9",
        "/library/metadata/201/clearLogo/3",
        "/library/metadata/203/art/4",
        "/library/collections/501/thumb/1",
        "/library/collections/501/art/2",
    ] {
        fake.add_picture(path, picture());
    }
    fake.add_collection(FakeCollection {
        section: "1".into(),
        rating_key: "501".into(),
        title: "Favorites".into(),
        items: vec!["101".into(), "102".into()],
        extra: serde_json::json!({
            "titleSort": "Faves", "summary": "Ours", "collectionSort": 2,
            "thumb": "/library/collections/501/thumb/1", "art": "/library/collections/501/art/2",
            "Field": [{ "name": "thumb", "locked": true }, { "name": "art", "locked": true }],
            "Label": [{ "tag": "Kometa" }],
        }),
        ..FakeCollection::default()
    });
    fake.add_collection(FakeCollection {
        section: "1".into(),
        rating_key: "502".into(),
        title: "Science fiction".into(),
        content: Some("/library/sections/1/all?type=1&genre=31".into()),
        items: vec!["101".into()],
        ..FakeCollection::default()
    });
    fake.add_collection(FakeCollection {
        section: "1".into(),
        rating_key: "503".into(),
        title: "The T films".into(),
        content: Some("/library/sections/1/all?type=1&title%3C=The".into()),
        items: vec!["101".into()],
        ..FakeCollection::default()
    });
    fake.add_hub(
        "1",
        serde_json::json!({ "identifier": "custom.collection.1.501", "promotedToRecommended": 1, "promotedToOwnHome": 1 }),
    );
    fake.add_hub("1", serde_json::json!({ "identifier": "custom.collection.1.502", "promotedToRecommended": 0 }));
    let playlist = |person: &str, key: &str, title: &str, kind: &str, items: &[&str]| FakePlaylist {
        person: person.into(),
        rating_key: key.into(),
        title: title.into(),
        kind: kind.into(),
        content: None,
        items: items.iter().map(|i| (*i).to_owned()).collect(),
    };
    fake.add_playlist(playlist("1", "601", "Evening", "video", &["101", "202"]));
    fake.add_playlist(playlist("1", "602", "Songs", "audio", &[]));
    fake.add_playlist(FakePlaylist {
        content: Some("/library/sections/1/all?type=1&unwatched=1".into()),
        ..playlist("1", "605", "Not seen yet", "video", &["102"])
    });
    fake.add_playlist(playlist("2", "604", "Cartoons", "video", &["101"]));
    fake.add_subscription(serde_json::json!({
        "key": 701, "type": 2, "targetLibrarySectionID": 2, "title": "Severance",
        "Setting": [
            { "id": "lineupChannel", "value": "4.1" }, { "id": "startOffsetMinutes", "value": 2 },
            { "id": "onlyNewAirings", "value": false },
            { "id": "autoDeletionItemPolicyUnwatchedLibrary", "value": 5 },
        ],
        "Directory": { "ratingKey": "9001", "type": "show", "title": "Severance" },
    }));
    fake.add_subscription(serde_json::json!({
        "key": 702, "type": 2, "targetLibrarySectionID": 2, "title": "Lost",
        "Setting": [{ "id": "lineupChannel", "value": "9.9" }],
        "Directory": { "ratingKey": "9002", "type": "show", "title": "Lost" },
    }));
}

impl Server {
    /// A Live TV channel, 4.1, with Severance in its guide tomorrow and
    /// the day after.
    async fn channel(&self) {
        let guide = Uuid::from_u128(77);
        let now = 1_795_000_000_000_i64;
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO connections (id, integration, name, roles, config, created, updated)
             VALUES (?1, 'xmltv', 'Guide', '[]', '{}', 0, 0)",
        )
        .bind(guide)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO live_guides (connection_id, position) VALUES (?1, 0)")
            .bind(guide)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO live_guide_channels (guide, channel, name, match_key, call_sign)
             VALUES (?1, 'ch4', 'Four', 'four', 'WFOU')",
        )
        .bind(guide)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO live_channels (id, name, search_name, number, guide, guide_channel, shown, rank, created)
             VALUES (?1, 'Four', 'four', '4.1', ?2, 'ch4', 1, 0, 0)",
        )
        .bind(Uuid::from_u128(78))
        .bind(guide)
        .execute(&mut *tx)
        .await
        .unwrap();
        for day in [1, 2] {
            let start = now + day * 86_400_000;
            sqlx::query(
                "INSERT INTO live_programs (guide, channel, start, stop, title, search_title, season, episode)
                 VALUES (?1, 'ch4', ?2, ?3, 'Severance', 'severance', 1, ?4)",
            )
            .bind(guide)
            .bind(start)
            .bind(start + 3_600_000)
            .bind(day)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
    }

    async fn collections(&self, library: Uuid) -> Vec<catalog::Collection> {
        let mut all = self.catalog.library_collections(library).await.unwrap();
        all.retain(|c| c.builtin.is_none());
        all.sort_by(|a, b| a.title.cmp(&b.title));
        all
    }

    async fn playlist(&self, profile: Uuid, title: &str) -> (catalog::Playlist, Vec<Uuid>) {
        let playlists = self.catalog.playlists(profile).await.unwrap();
        let playlist = playlists.into_iter().find(|p| p.title == title).unwrap_or_else(|| panic!("no {title}"));
        let entries = self.catalog.playlist_entries(&catalog::Access::everything(), &playlist).await.unwrap();
        (playlist, entries.into_iter().map(|e| e.work).collect())
    }

    async fn field(&self, work: Uuid, field: &str) -> (serde_json::Value, String) {
        let fields = self.catalog.work_fields(work).await.unwrap().unwrap();
        let f = fields.into_iter().find(|f| f.field == field).unwrap();
        (f.value, f.source)
    }

    async fn works_of(&self, collection: &catalog::Collection) -> Vec<Uuid> {
        let access = catalog::Access::everything();
        self.catalog.collection_works(&access, self.profile, collection, None, 0, 100).await.unwrap().0
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(self.db.read()).await.unwrap()
    }
}

/// The library's care (moving-in.md#the-librarys-care), end to end, and
/// brought once: moving in again finds what it made, and leaves what was
/// changed here since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_brings_the_librarys_care_once() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.channel().await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let mut ratings_written = s.moving_in.ratings_written();
    let mut changes = s.moving_in.works_written();
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let report = s.moving_in.report().await.unwrap().expect("the report");
    let text = report.to_string();
    assert!(!text.contains("Kometa"), "the report never names the tool: {text}");
    let films = s.library_named("Films").await;
    let tv = s.library_named("TV").await;
    // Each library whose ratings and labels it wrote is told, so what
    // plays there is checked against them: Films (Arrival's), not TV,
    // where it wrote none.
    let told: Vec<Uuid> = std::iter::from_fn(|| ratings_written.try_recv().ok()).collect();
    assert_eq!(told, [films], "TV is {tv}");

    // Collections: in Plex's order, the smart one translated, the other
    // as Plex lists it with why; the tool's marked, with its sort title,
    // its poster, and on the rows Plex promoted it to.
    let collections = s.collections(films).await;
    let titles: Vec<&str> = collections.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Favorites", "Science fiction", "The T films"], "{collections:?}");
    let favorites = &collections[0];
    assert_eq!(favorites.kind, catalog::CollectionKind::Manual);
    assert_eq!(favorites.summary.as_deref(), Some("Ours"));
    // Its poster and background chosen on Plex, brought and shown.
    let art = s.catalog.collection_art(&[favorites.id]).await.unwrap().remove(&favorites.id).unwrap();
    assert!(art.plex_poster.is_some() && art.plex_backdrop.is_some(), "{art:?}");
    assert!(matches!(&art.poster, catalog::ArtChoice::Own { source, .. } if source == "plex"), "{art:?}");
    assert!(matches!(&art.backdrop, catalog::ArtChoice::Own { source, .. } if source == "plex"), "{art:?}");
    let sort_title: Option<String> = sqlx::query_scalar("SELECT sort_title FROM collections WHERE id = ?1")
        .bind(favorites.id)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(sort_title.as_deref(), Some("faves"), "as the sort key");
    assert_eq!(s.works_of(favorites).await, vec![s.arrival], "Dune's file isn't here");
    assert_eq!(collections[1].kind, catalog::CollectionKind::Smart);
    let rule = format!("{:?}", collections[1].rule.as_ref().unwrap());
    assert!(rule.contains("Science Fiction"), "{rule}");
    assert_eq!(collections[2].kind, catalog::CollectionKind::Manual);
    let brought = report["care"]["collections"].as_array().unwrap();
    let outcome = |key: &str| brought.iter().find(|c| c["plex_key"] == key).unwrap().clone();
    assert_eq!(outcome("501")["by_a_tool"], true);
    // Kept by a tool not yet named: the tool's token takes it over at its
    // first change, as one it made does.
    assert_eq!((favorites.kept_by, favorites.kept_by_name.as_deref()), (Some(Uuid::nil()), Some("")));
    assert_eq!(collections[1].kept_by, None);
    assert_eq!(outcome("501")["not_found"], 1);
    assert!(outcome("501")["not_kept"].as_array().is_none_or(|n| n.is_empty()), "the poster comes too");
    assert_eq!(outcome("502")["how"], "smart");
    assert_eq!(outcome("503")["how"], "as_listed");
    assert_eq!(outcome("503")["not_kept"][0]["why"], "no_such_comparison");
    assert!(!outcome("503")["not_kept"][0]["words"].as_str().unwrap().is_empty(), "said in plain words");
    let home = s.catalog.row_collections(catalog::RowPlace::Home).await.unwrap();
    assert!(home.iter().any(|c| c.id == favorites.id), "on Home");
    let library_rows = s.catalog.row_collections(catalog::RowPlace::Library(films)).await.unwrap();
    assert!(library_rows.iter().any(|c| c.id == favorites.id), "on Films' home");
    assert!(!library_rows.iter().any(|c| c.id == collections[1].id), "not promoted");

    // Playlists: each person's, video only, a smart one naming the library
    // it's of, as Home videos holds movies too.
    // The episode with a file: the DVR rule's Severance makes a work of
    // the episode the guide has next, with none.
    let episodes: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT w.id FROM works w JOIN copies c ON c.work_id = w.id WHERE w.kind = 'episode'",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    let [episode] = episodes[..] else { panic!("one episode with a file: {episodes:?}") };
    let (_, evening) = s.playlist(s.profile, "Evening").await;
    assert_eq!(evening, vec![s.arrival, episode]);
    let (not_seen, _) = s.playlist(s.profile, "Not seen yet").await;
    let here = serde_json::json!({ "field": "library", "op": "is", "values": [films.simple().to_string()] });
    let unwatched = serde_json::json!({ "field": "watch_state", "op": "is", "values": ["unwatched"] });
    assert_eq!(not_seen.rule.as_ref().unwrap().to_json()["match"]["all"], serde_json::json!([here, unwatched]));
    assert!(s.catalog.playlists(s.profile).await.unwrap().iter().all(|p| p.title != "Songs"), "music stays behind");
    let (robin, _) = s.profile_named("Robin").await.unwrap();
    let (_, cartoons) = s.playlist(robin, "Cartoons").await;
    assert_eq!(cartoons, vec![s.arrival]);
    let playlists = report["care"]["playlists"].as_array().unwrap();
    let not_seen = playlists.iter().find(|p| p["plex_key"] == "605").unwrap();
    assert_eq!(not_seen["how"], "smart");
    assert!(not_seen["not_kept"].as_array().is_none_or(|n| n.is_empty()), "{not_seen}");

    // Edits: the owner's, so refreshes keep them; a label; what has no
    // field here counted.
    assert_eq!(s.field(s.arrival, "summary").await, (serde_json::json!("Edited on Plex"), "owner".to_owned()));
    assert_eq!(s.field(s.arrival, "content_rating").await.0, serde_json::json!("12A"));
    let facts = s.catalog.work_facts(&[s.arrival]).await.unwrap().remove(&s.arrival).unwrap();
    assert_eq!(facts.rating_country.as_deref(), Some("GB"), "read by Britain's table, as Plex gave it");
    assert_eq!(s.catalog.work_labels(s.arrival).await.unwrap(), ["Kids"]);
    assert_eq!(report["care"]["edits"]["not_kept"]["studio"], 1);
    // What only the move needed is forgotten as it ends; what moving in
    // again needs stays.
    assert_eq!(s.count("SELECT COUNT(*) FROM moving_in_brought WHERE kind = 'labels'").await, 0);
    assert!(s.count("SELECT COUNT(*) FROM moving_in_brought WHERE kind = 'edit'").await > 0);

    // Pictures: Arrival's poster, the show's logo, the season's background.
    assert!(s.catalog.owner_picture(s.arrival, "poster").await.unwrap().flatten().is_some());
    let size: (i64, i64) =
        sqlx::query_as("SELECT width, height FROM artwork WHERE work_id = ?1 AND kind = 'poster' AND source = 'owner'")
            .bind(s.arrival)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(size, (4, 6), "as it's seen, turned as its EXIF says");
    let show: Uuid = sqlx::query_scalar("SELECT root_id FROM works WHERE id = ?1")
        .bind(episode)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert!(s.catalog.owner_picture(show, "logo").await.unwrap().flatten().is_some());
    let season: Uuid = sqlx::query_scalar("SELECT parent_id FROM works WHERE id = ?1")
        .bind(episode)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert!(s.catalog.owner_picture(season, "backdrop").await.unwrap().flatten().is_some());
    assert_eq!(report["care"]["artwork"]["pictures"], 3);
    let changed: Vec<_> = std::iter::from_fn(|| changes.try_recv().ok()).collect();
    assert!(changed.contains(&show) && changed.contains(&season), "pictures");
    assert!(
        changed.iter().filter(|w| **w == s.arrival).count() >= 4,
        "fields, a rating with its country, labels and poster"
    );

    // Markers: intros and credits, not commercials.
    assert_eq!(s.count("SELECT COUNT(*) FROM markers WHERE source = 'plex'").await, 3);
    assert_eq!(s.count("SELECT COUNT(*) FROM markers WHERE kind = 'commercial'").await, 0);

    // DVR rules: Severance's on 4.1, made; Lost's channel isn't here.
    let owner = live::recordings::Asker { profile: s.profile, admin: true };
    let rules = s.recordings.rules(&owner).await.unwrap();
    assert_eq!(rules.len(), 1, "{rules:?}");
    assert_eq!(rules[0].library, tv);
    assert_eq!(rules[0].padding_before, 120);
    let made = report["care"]["recording_rules"].as_array().unwrap();
    let lost = made.iter().find(|r| r["plex_key"] == "702").unwrap();
    assert_eq!(lost["why"], "channel_not_found");
    assert_eq!(lost["channel"], "9.9");

    // The library's summaries count what came.
    let films_progress = report["libraries"].as_array().unwrap().iter().find(|l| l["section"] == "1").unwrap();
    assert_eq!(films_progress["collections"], 3);
    assert_eq!(films_progress["markers"], 1);

    // Changed here since: the summary, and a collection taken off its row.
    s.catalog
        .edit_work(s.arrival, &[("summary".to_owned(), catalog::Edit::Set(serde_json::json!("Ours here")))])
        .await
        .unwrap();
    s.catalog.set_rows(catalog::RowPlace::Home, &[]).await.unwrap();
    // And Robin's playlist, removed.
    let (cartoons, _) = s.playlist(robin, "Cartoons").await;
    s.catalog.remove_playlist(robin, cartoons.id).await.unwrap();
    // An edit brought to a work gone since.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO moving_in_brought (server_id, kind, plex_key, target, value) VALUES (?1, 'edit', 'gone:summary', ?2, '{}')",
    )
    .bind(MACHINE)
    .bind(Uuid::from_u128(404))
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // Move in again: nothing twice, and what changed here stays.
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.collections(films).await.len(), 3, "found again");
    assert_eq!(s.works_of(favorites).await, vec![s.arrival]);
    assert_eq!(s.playlist(s.profile, "Evening").await.1, vec![s.arrival, episode], "nothing added twice");
    assert!(s.catalog.playlists(robin).await.unwrap().is_empty(), "a playlist removed here stays removed");
    assert_eq!(s.field(s.arrival, "summary").await.0, serde_json::json!("Ours here"), "the edit made here stays");
    assert!(s.catalog.row_collections(catalog::RowPlace::Home).await.unwrap().is_empty(), "a row taken off stays off");
    assert_eq!(s.recordings.rules(&owner).await.unwrap().len(), 1, "the rule found again");
    assert_eq!(s.count("SELECT COUNT(*) FROM markers WHERE source = 'plex'").await, 3);
    let again = s.moving_in.report().await.unwrap().unwrap();
    let again_brought = again["care"]["collections"].as_array().unwrap();
    assert!(again_brought.iter().all(|c| c["how"] == "found_again"), "{again_brought:?}");
    let again_playlists = again["care"]["playlists"].as_array().unwrap();
    assert!(
        again_playlists.iter().any(|p| p["plex_key"] == "604" && p["how"] == "removed_here"),
        "{again_playlists:?}"
    );
    assert_eq!(again["care"]["artwork"]["pictures"], 0, "the same pictures aren't brought again");
    assert_eq!(again["care"]["edits"]["kept_here"], 1);
    assert_eq!(
        s.count("SELECT COUNT(*) FROM moving_in_brought WHERE plex_key = 'gone:summary'").await,
        0,
        "what was brought to a work gone is forgotten"
    );
}

impl Server {
    /// A work's rating and the age it's read as.
    async fn rating(&self, work: Uuid) -> (Option<String>, Option<i64>) {
        let row = sqlx::query("SELECT content_rating, min_age FROM works WHERE id = ?1")
            .bind(work)
            .fetch_one(self.db.read())
            .await
            .unwrap();
        (row.get(0), row.get(1))
    }
}

/// Plex's listings leave out the fields it locks, as a real server does:
/// the move reads the titles found whole, 50 at a time
/// (`/library/metadata/1,2,3`), so every edit comes, episodes' too; and a
/// rating that is a bare age written in two digits ("06") is that age.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn locked_fields_are_read_whole_in_batches() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.set_extra(
        "101",
        serde_json::json!({ "Field": [{ "name": "contentRating", "locked": true }], "contentRating": "06" }),
    );
    fake.set_extra(
        "201",
        serde_json::json!({
            "Field": [{ "name": "contentRating", "locked": true }, { "name": "label", "locked": true }],
            "contentRating": "16",
        }),
    );
    let s = server(&fake).await;
    // 60 more episodes, each retitled on Plex.
    for n in 2..=61 {
        fake.add_title(FakeTitle {
            title: format!("Edited {n}"),
            extra: serde_json::json!({
                "Field": [{ "name": "title", "locked": true }], "contentRating": "TV-MA",
            }),
            ..episode(&s, n, &format!("{}", 300 + n))
        });
    }
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;

    // A bare age, kept as the owner wrote it, read as that age.
    assert_eq!(s.rating(s.arrival).await, (Some("06".to_owned()), Some(6)));
    assert_eq!(s.field(s.arrival, "content_rating").await.1, "owner");
    let show = s.only("show").await;
    assert_eq!(s.rating(show).await, (Some("16".to_owned()), Some(16)));
    // Every episode's title, the rating Plex didn't lock left as it was.
    let titles: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT title, content_rating FROM works WHERE kind = 'episode' AND title LIKE 'Edited %'")
            .fetch_all(s.db.read())
            .await
            .unwrap();
    assert_eq!(titles.len(), 60, "{titles:?}");
    assert!(titles.iter().all(|(_, rating)| rating.as_deref() != Some("TV-MA")), "{titles:?}");

    // Read in batches of at most 50, the token never in an address.
    let requests = fake.requests();
    // Items read whole, not their pictures (`/library/metadata/1/thumb/2`).
    let whole: Vec<&String> = requests
        .iter()
        .filter(|r| {
            r.split('?').next().unwrap().strip_prefix("GET /library/metadata/").is_some_and(|k| !k.contains('/'))
        })
        .collect();
    assert!(whole.iter().any(|r| r.contains(',')), "batched: {whole:?}");
    for r in &whole {
        let keys = r.trim_start_matches("GET /library/metadata/").split('?').next().unwrap();
        assert!(keys.split(',').count() <= 50, "{r}");
    }
    // A movie, a show and two batches of episodes. Pictures reuse the locks.
    assert_eq!(whole.len(), 4, "{whole:?}");
    assert!(requests.iter().all(|r| !r.contains("srv-") && !r.contains("Token")), "{requests:?}");
}

fn episode(s: &Server, n: i64, key: &str) -> FakeTitle {
    let file = format!("Severance - S01E{n:02}.mkv");
    std::fs::write(s.media.path().join("TV/Severance/Season 01").join(&file), b"sev").unwrap();
    FakeTitle {
        show: Some("201".to_owned()),
        season: Some(1),
        episode: Some(n),
        ..title(
            "2",
            key,
            4,
            &format!("Episode {n}"),
            &format!("tvdb://9{n:03}"),
            Some((&format!("/plex/media/TV/Severance/Season 01/{file}"), 3)),
        )
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_viewer_who_finished_every_episode_has_watched_the_show() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    fake.add_title(episode(&s, 2, "203"));
    for (person, key) in [("1", "202"), ("2", "202"), ("2", "203")] {
        fake.watched(person, key, FakeState { views: 1, last_viewed: Some(1_790_000_000), ..FakeState::default() });
    }
    for (key, title, filter) in [("501", "Unwatched", "show.unwatchedLeaves=1"), ("502", "Watched", "show.unwatched=0")]
    {
        fake.add_collection(FakeCollection {
            section: "2".into(),
            rating_key: key.into(),
            title: title.into(),
            content: Some(format!("/library/sections/2/all?type=2&{filter}")),
            ..FakeCollection::default()
        });
    }
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "2".into(), becomes: Becomes::Profile, profile: None, pin: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let show = s.only("show").await;
    let robin = s.profile_named("Robin").await.unwrap().0;
    let collections = s.collections(s.library_named("TV").await).await;
    assert_eq!(collections.len(), 2);
    for collection in &collections {
        assert_eq!(collection.kind, catalog::CollectionKind::Smart);
        let finished = s
            .catalog
            .collection_works(&catalog::Access::everything(), robin, collection, None, 0, 100)
            .await
            .unwrap()
            .0;
        assert_eq!(s.works_of(collection).await.contains(&show), collection.title == "Unwatched");
        assert_eq!(finished.contains(&show), collection.title == "Watched");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_busy_metadata_service_pauses_the_move_even_when_plex_answers() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.set_extra(
        "101",
        serde_json::json!({ "Field": [{ "name": "contentRating", "locked": true }], "contentRating": "gb/15" }),
    );
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_metadata_busy(true);
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;
    fake.set_metadata_busy(false);
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.rating(s.arrival).await.0.as_deref(), Some("15"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_poster_cannot_hold_back_hidden_labels() {
    let fake = FakePlex::start().await;
    plex(&fake);
    // A poster path that stays busy.
    fake.busy_item("poster");
    fake.set_extra(
        "101",
        serde_json::json!({
            "Field": [{"name": "thumb", "locked": true}, {"name": "contentRating", "locked": true}],
            "thumb": "/library/metadata/poster", "contentRating": "03",
            "Label": [{"id": 41, "tag": "Horror"}],
        }),
    );
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    let waiting = s.until(MoveStateName::WaitingForPlex).await;
    assert_eq!(waiting.run.unwrap().step, "artwork");
    let robin = s.profile_named("Robin").await.unwrap().0;
    let limits = s.limits.get(robin).await.unwrap().unwrap();
    let mut rule = limits.rule(limits::Month::of_ms(1_790_000_000_000));
    let restricted = catalog::Access::new(limits.libraries.clone(), vec![rule.clone()]);
    assert!(!s.catalog.sees(&restricted, s.arrival).await.unwrap());
    rule.hidden.clear();
    assert!(s.catalog.sees(&catalog::Access::new(limits.libraries, vec![rule]), s.arrival).await.unwrap());

    // The retry starts at artwork with no paths left in memory.
    let path = "/library/metadata/101/thumb/9";
    fake.set_extra("101", serde_json::json!({"Field": [{"name": "thumb", "locked": true}], "thumb": path}));
    fake.add_picture(path, picture());
    s.until(MoveStateName::Finished).await;
    assert!(s.catalog.owner_picture(s.arrival, "poster").await.unwrap().flatten().is_some());
    assert_eq!(s.moving_in.report().await.unwrap().unwrap()["care"]["artwork"]["pictures"], 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adjacent_damaged_episodes_leave_the_rest_of_the_batch_intact() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let locked = |rating: &str| serde_json::json!({ "Field": [{ "name": "contentRating", "locked": true }], "contentRating": rating });
    fake.set_extra("101", locked("gb/15"));
    fake.set_extra("201", locked("in/U/A 13+"));
    fake.break_item("101");
    fake.break_item("202");
    let s = server(&fake).await;
    fake.add_title(episode(&s, 2, "203"));
    fake.add_title(episode(&s, 3, "204"));
    fake.break_item("203");
    fake.set_extra("204", locked("gb/12"));
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    assert_ne!(s.rating(s.arrival).await.0.as_deref(), Some("15"));
    let show = s.only("show").await;
    // The country Plex writes before it goes, the board's own slash stays.
    assert_eq!(s.rating(show).await.0.as_deref(), Some("U/A 13+"));
    assert_eq!(s.count("SELECT COUNT(*) FROM works WHERE kind = 'episode' AND content_rating = '12'").await, 1);
    let report = s.moving_in.report().await.unwrap().unwrap();
    let problems = report["care"]["problems"].as_array().unwrap();
    assert!(problems.iter().any(|p| p == "edits_unread"), "{problems:?}");
    assert!(problems.iter().any(|p| p == "artwork_unread"), "{problems:?}");
}

/// Moving in again with matches and edits brings the edits an earlier
/// move didn't (moving-in.md#moving-in-again): one made without them, or
/// before Plex's locks were read whole. A field changed here since stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_in_again_brings_edits_left_behind() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.set_extra(
        "101",
        serde_json::json!({
            "Field": [{ "name": "contentRating", "locked": true }, { "name": "summary", "locked": true }],
            "contentRating": "13", "summary": "Edited on Plex",
        }),
    );
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let leave_sam =
        || vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }];
    let without = StartRequest {
        people: leave_sam(),
        bring: Some(moving_in::Bring { matches_and_edits: false, ..moving_in::Bring::default() }),
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, without).await.unwrap();
    s.until(MoveStateName::Finished).await;
    assert_ne!(s.rating(s.arrival).await.0.as_deref(), Some("13"), "not brought yet");

    // The summary changed here since.
    s.catalog
        .edit_work(s.arrival, &[("summary".to_owned(), catalog::Edit::Set(serde_json::json!("Ours here")))])
        .await
        .unwrap();

    // Moving in again, with matches and edits.
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in
        .start(s.account, s.profile, StartRequest { people: leave_sam(), ..StartRequest::default() })
        .await
        .unwrap();
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.rating(s.arrival).await, (Some("13".to_owned()), Some(13)));
    assert_eq!(s.field(s.arrival, "summary").await, (serde_json::json!("Ours here"), "owner".to_owned()));
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["edits"]["fields"], 1, "{}", report["care"]["edits"]);
    assert_eq!(report["care"]["edits"]["kept_here"], 1);
}

/// A move again that finds the ratings, their countries and the labels as
/// the last one left them writes nothing, so what plays isn't checked again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_again_that_changes_no_rating_tells_no_library() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.channel().await;
    let request = || StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        ..StartRequest::default()
    };
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, request()).await.unwrap();
    s.until(MoveStateName::Finished).await;

    let mut ratings_written = s.moving_in.ratings_written();
    let mut changes = s.moving_in.works_written();
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, request()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let told: Vec<Uuid> = std::iter::from_fn(|| ratings_written.try_recv().ok()).collect();
    assert!(told.is_empty(), "nothing changed: {told:?}");
    assert!(changes.try_recv().is_err());
}

/// A move halted as it makes a collection or a playlist leaves none of it,
/// and makes it once, whole, as it goes on (moving-in.md#errors).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_the_move_halted_making_isnt_here_until_its_whole() {
    for (key, lists) in [
        ("501", "SELECT COUNT(*) FROM collections WHERE title = 'Favorites'"),
        ("1:601", "SELECT COUNT(*) FROM playlists WHERE title = 'Evening'"),
    ] {
        let fake = FakePlex::start().await;
        plex(&fake);
        care(&fake);
        let s = server(&fake).await;
        // The last thing done for one is keeping what it became.
        s.execute_made(format!(
            "CREATE TRIGGER halts BEFORE INSERT ON moving_in_brought WHEN NEW.plex_key = '{key}'
             BEGIN SELECT RAISE(ABORT, 'refused'); END"
        ))
        .await;
        s.begin(&fake, without_sam()).await;
        s.refused().await;
        assert_eq!(s.count(lists).await, 0);
        s.execute("DROP TRIGGER halts").await;

        let care = s.care().await;
        let favorites = care.collections.iter().find(|c| c.plex_key == "501").unwrap();
        assert_eq!((favorites.how, &favorites.problem), (moving_in::BroughtAs::Manual, &None), "not found again");
        let evening = care.playlists.iter().find(|p| p.plex_key == "601").unwrap();
        assert_eq!((evening.how, &evening.problem), (moving_in::BroughtAs::Manual, &None), "not found again");
        assert_eq!(s.count(lists).await, 1);
        assert_eq!(s.count("SELECT COUNT(*) FROM collections WHERE sort_title = 'faves'").await, 1);
    }
}

/// Favorites and Evening, in Films and as Alex's, by Plex's order for a
/// collection listed by title.
fn favorites_and_evening(fake: &FakePlex) {
    fake.add_collection(FakeCollection {
        section: "1".into(),
        rating_key: "501".into(),
        title: "Favorites".into(),
        items: vec!["101".into()],
        extra: serde_json::json!({ "collectionSort": 1 }),
        ..FakeCollection::default()
    });
    fake.add_playlist(FakePlaylist {
        person: "1".into(),
        rating_key: "601".into(),
        title: "Evening".into(),
        kind: "video".into(),
        content: None,
        items: vec!["101".into(), "202".into()],
    });
}

/// A rule from a newer version of the server, as it's kept.
const NEWER_RULE: &str = r#"{"version":99,"kind":"movie","match":{"all":[]}}"#;

impl Server {
    /// Makes `list` (the collection Favorites or the playlist Evening)
    /// smart, by a rule this version can't read.
    async fn give_newer_rule(&self, list: &str) {
        let (smart, emptied) = match list {
            "Favorites" => (
                "UPDATE collections SET kind = 'smart', sort = 'custom', rule = ?1 WHERE title = 'Favorites'",
                "DELETE FROM collection_works",
            ),
            _ => ("UPDATE playlists SET rule = ?1 WHERE title = 'Evening'", "DELETE FROM playlist_entries"),
        };
        let mut tx = self.db.write().await.unwrap();
        assert_eq!(sqlx::query(smart).bind(NEWER_RULE).execute(&mut *tx).await.unwrap().rows_affected(), 1);
        sqlx::query(emptied).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// `list` is there once, as [`Self::give_newer_rule`] left it.
    async fn keeps_newer_rule(&self, list: &str) {
        let (kept, held) = match list {
            "Favorites" => (
                "SELECT kind || ' ' || sort || ' ' || rule FROM collections WHERE title = 'Favorites'",
                "SELECT COUNT(*) FROM collection_works",
            ),
            _ => (
                "SELECT 'smart custom ' || rule FROM playlists WHERE title = 'Evening'",
                "SELECT COUNT(*) FROM playlist_entries",
            ),
        };
        let kept: Vec<String> = sqlx::query_scalar(kept).fetch_all(self.db.read()).await.unwrap();
        assert_eq!(kept, [format!("smart custom {NEWER_RULE}")]);
        assert_eq!(self.count(held).await, 0, "a smart one holds nothing itself");
    }

    /// Runs the move until it halts with every collection (or playlist, as
    /// `lists` says) made, but its library or person not yet done; it's
    /// tried again once the clock moves.
    async fn halted_with_made(&self, fake: &FakePlex, lists: &str) {
        let halts = format!(
            "CREATE TRIGGER halts BEFORE UPDATE ON moving_in_runs
             WHEN NEW.progress LIKE '%\"{lists}:1\"%'
             BEGIN SELECT RAISE(ABORT, 'refused'); END"
        );
        self.execute_made(halts).await;
        self.begin(fake, without_sam()).await;
        self.refused().await;
        self.execute("DROP TRIGGER halts").await;
    }
}

/// A smart collection or playlist here with a Plex one's title, whose rule
/// this version can't read, is found again and left as it is, like any
/// smart one (moving-in.md#moving-in-again), and the move goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_smart_list_whose_rule_cant_be_read_is_found_again_and_left() {
    let fake = FakePlex::start().await;
    plex(&fake);
    favorites_and_evening(&fake);
    let s = server(&fake).await;
    let favorites = s.add_favorites(&[]).await;
    let everything = catalog::Access::everything();
    let evening = s.catalog.add_playlist(&everything, s.profile, "Evening", None, &[]).await.unwrap().id;
    for list in ["Favorites", "Evening"] {
        s.give_newer_rule(list).await;
    }

    for request in [without_sam(), StartRequest { again: true, ..StartRequest::default() }] {
        s.begin(&fake, request).await;
        let care = s.care().await;
        let [collection] = &care.collections[..] else { panic!("{:?}", care.collections) };
        assert_eq!((collection.collection, collection.how), (Some(favorites), moving_in::BroughtAs::FoundAgain));
        assert_eq!(collection.problem, None);
        let [playlist] = &care.playlists[..] else { panic!("{:?}", care.playlists) };
        assert_eq!((playlist.playlist, playlist.how), (Some(evening), moving_in::BroughtAs::FoundAgain));
        for list in ["Favorites", "Evening"] {
            s.keeps_newer_rule(list).await;
        }
    }
}

/// The same for one this move made before it halted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_given_a_rule_that_cant_be_read_while_the_move_was_halted_is_left() {
    for (lists, list) in [("collections", "Favorites"), ("playlists", "Evening")] {
        let fake = FakePlex::start().await;
        plex(&fake);
        favorites_and_evening(&fake);
        let s = server(&fake).await;
        s.halted_with_made(&fake, lists).await;
        s.give_newer_rule(list).await;
        assert_eq!(s.care().await.collections[0].problem, None);
        s.keeps_newer_rule(list).await;
    }
}

/// Heat, Up and Alien beside Arrival in Films, here and on Plex, where the
/// collection Favorites holds Up, Arrival, Alien and Heat, in that order,
/// with a poster chosen there. Alien's place in the library is kept in
/// `was`, to put back.
async fn four_films(fake: &FakePlex) -> (Server, [Uuid; 4]) {
    plex(fake);
    let s = server(fake).await;
    for (key, name) in [("111", "Heat"), ("112", "Up"), ("113", "Alien")] {
        let folder = s.media.path().join(format!("Films/{name}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{name}.mkv")), name).unwrap();
        let file = format!("/plex/media/Films/{name}/{name}.mkv");
        let size = i64::try_from(name.len()).unwrap();
        fake.add_title(title("1", key, 1, name, &format!("tmdb://{key}"), Some((&file, size))));
    }
    s.scan("Films").await;
    fake.add_picture("/library/collections/501/thumb/1", picture());
    fake.add_collection(FakeCollection {
        section: "1".into(),
        rating_key: "501".into(),
        title: "Favorites".into(),
        items: ["112", "101", "113", "111"].map(str::to_owned).to_vec(),
        extra: serde_json::json!({
            "collectionSort": 2, "thumb": "/library/collections/501/thumb/1",
            "Field": [{ "name": "thumb", "locked": true }],
        }),
        ..FakeCollection::default()
    });
    s.execute(
        "CREATE TABLE was AS SELECT * FROM library_works WHERE work_id = (SELECT id FROM works WHERE title = 'Alien')",
    )
    .await;
    let mut films = [Uuid::nil(); 4];
    for (film, name) in films.iter_mut().zip(["Up", "Arrival", "Alien", "Heat"]) {
        *film = sqlx::query_scalar("SELECT id FROM works WHERE title = ?1")
            .bind(name)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    }
    (s, films)
}

impl Server {
    /// Makes a collection of Films called Favorites, as if by hand.
    async fn add_favorites(&self, works: &[Uuid]) -> Uuid {
        let new = catalog::NewCollection {
            library: self.library_named("Films").await,
            title: "Favorites".into(),
            summary: None,
            rule: None,
            works: works.to_vec(),
            builtin: None,
            kept_by: None,
        };
        self.catalog.add_collection(new).await.unwrap().id
    }

    /// A move as `request` asks, begun with a sign-in of its own.
    async fn begin(&self, fake: &FakePlex, request: StartRequest) {
        self.signed_in(fake).await;
        let _ = self.plan().await;
        self.moving_in.start(self.account, self.profile, request).await.unwrap();
    }

    /// What became of the library's care, once the move ends.
    async fn care(&self) -> moving_in::Care {
        self.until(MoveStateName::Finished).await.run.unwrap().progress.care
    }

    /// The only collection of Films, with its works in order.
    async fn favorites(&self) -> (Uuid, Vec<Uuid>) {
        let collections = self.collections(self.library_named("Films").await).await;
        let [favorites] = &collections[..] else { panic!("{collections:?}") };
        (favorites.id, self.works_of(favorites).await)
    }
}

/// A title removed just as its collection is made is left out alone: the
/// rest are added in Plex's order, and moving in again adds it once it's
/// back, and nothing twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_gone_as_its_collection_is_made_is_left_out_alone() {
    let fake = FakePlex::start().await;
    let (s, [up, arrival, alien, heat]) = four_films(&fake).await;
    // Removed once the move has found the titles, and before it adds them.
    s.execute(
        "CREATE TRIGGER alien_goes AFTER INSERT ON collections WHEN NEW.title = 'Favorites'
         BEGIN DELETE FROM library_works WHERE work_id IN (SELECT work_id FROM was); END",
    )
    .await;
    s.begin(&fake, without_sam()).await;
    let care = s.care().await;
    let brought = &care.collections[0];
    let (favorites, works) = s.favorites().await;
    assert_eq!(works, [up, arrival, heat], "{brought:?}");
    assert_eq!((brought.collection, brought.how), (Some(favorites), moving_in::BroughtAs::Manual));
    assert_eq!((brought.works, brought.not_found, &brought.problem), (3, 1, &None));

    s.execute("INSERT INTO library_works SELECT * FROM was").await;
    for _ in 0..2 {
        s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
        let care = s.care().await;
        let brought = &care.collections[0];
        assert_eq!((brought.works, brought.not_found, &brought.problem), (4, 0, &None));
        assert_eq!(s.favorites().await, (favorites, vec![up, arrival, heat, alien]));
    }
}

/// The same for a collection found again, which keeps what it held first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_gone_as_a_collection_found_again_is_filled_is_left_out_alone() {
    let fake = FakePlex::start().await;
    let (s, [up, arrival, _, heat]) = four_films(&fake).await;
    let favorites = s.add_favorites(&[heat]).await;
    // It asks for the poster after finding the titles, and before it adds
    // them.
    fake.hold_path(Some("library/collections/501/thumb/1"));
    s.begin(&fake, without_sam()).await;
    s.asked_held(&fake).await;
    s.execute("DELETE FROM library_works WHERE work_id IN (SELECT work_id FROM was)").await;
    fake.hold_path(None);
    let care = s.care().await;
    let brought = &care.collections[0];
    assert_eq!(s.favorites().await, (favorites, vec![heat, up, arrival]), "{brought:?}");
    assert_eq!(brought.how, moving_in::BroughtAs::FoundAgain);
    assert_eq!((brought.works, brought.not_found, &brought.problem), (3, 1, &None));
}

/// The episode is merged into Arrival, as a merge does it: its copies are
/// another's, and it's gone.
const EPISODE_MERGED: &str = "UPDATE copies SET work_id = (SELECT id FROM works WHERE title = 'Arrival')
     WHERE work_id = (SELECT id FROM works WHERE kind = 'episode');
     DELETE FROM works WHERE kind = 'episode';";
/// Up is merged into Arrival, as a merge does it while nobody's marks are on
/// Up yet: its copies are Arrival's, and it's gone.
const UP_MERGED: &str = "UPDATE copies SET work_id = (SELECT id FROM works WHERE title = 'Arrival')
         WHERE work_id = (SELECT id FROM works WHERE title = 'Up');
     DELETE FROM works WHERE title = 'Up';";
/// The episode's files are gone, its record still kept.
const EPISODE_REMOVED: &str = "DELETE FROM library_works WHERE kind = 'episode';";

/// A title found and gone before the playlists are brought is left out of
/// them alone, one made and one found again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_gone_before_its_playlist_is_left_out_alone() {
    for (here_already, goes) in [(false, EPISODE_MERGED), (true, EPISODE_MERGED), (true, EPISODE_REMOVED)] {
        let fake = FakePlex::start().await;
        plex(&fake);
        favorites_and_evening(&fake);
        let s = server(&fake).await;
        if here_already {
            s.catalog.add_playlist(&catalog::Access::everything(), s.profile, "Evening", None, &[]).await.unwrap();
        }
        fake.hold_path(Some("playlists/601/items"));
        s.begin(&fake, without_sam()).await;
        s.asked_held(&fake).await;
        s.execute(goes).await;
        fake.hold_path(None);
        let care = s.care().await;
        let brought = &care.playlists[0];
        assert_eq!((brought.works, brought.not_found, &brought.problem), (1, 1, &None));
        assert_eq!(s.playlist(s.profile, "Evening").await.1, [s.arrival], "{brought:?}");
        assert_eq!(s.count("SELECT COUNT(*) FROM playlist_entries").await, 1, "nor one that's hidden");
    }
}

/// A move halted after making a playlist finds it as it was made once it
/// goes on, though a title of it was merged into another meanwhile and one
/// removed, and adds nothing twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_playlist_made_before_a_halt_is_kept_though_titles_went() {
    let fake = FakePlex::start().await;
    let (s, [up, arrival, alien, heat]) = four_films(&fake).await;
    fake.add_playlist(FakePlaylist {
        person: "1".into(),
        rating_key: "602".into(),
        title: "Films".into(),
        kind: "video".into(),
        content: None,
        items: ["112", "101", "113", "111", "101"].map(str::to_owned).to_vec(),
    });
    s.halted_with_made(&fake, "playlists").await;
    assert_eq!(s.playlist(s.profile, "Films").await.1, [up, arrival, alien, heat, arrival]);
    s.execute(
        "UPDATE playlist_entries SET work_id = (SELECT id FROM works WHERE title = 'Arrival')
             WHERE work_id = (SELECT id FROM works WHERE title = 'Up');
         UPDATE copies SET work_id = (SELECT id FROM works WHERE title = 'Arrival')
             WHERE work_id = (SELECT id FROM works WHERE title = 'Up');
         DELETE FROM works WHERE title = 'Up';
         DELETE FROM library_works WHERE work_id IN (SELECT work_id FROM was);",
    )
    .await;
    let care = s.care().await;
    assert_eq!(s.playlist(s.profile, "Films").await.1, [arrival, arrival, heat, arrival]);
    assert_eq!(s.count("SELECT COUNT(*) FROM playlist_entries").await, 5, "the removed one hidden, none twice");
    let films = care.playlists.iter().find(|p| p.plex_key == "602").unwrap();
    assert_eq!((films.how, films.works, films.not_found), (moving_in::BroughtAs::Manual, 5, 0));
    let asked = fake.requests().iter().filter(|r| r.contains("playlists/602/items")).count();
    assert_eq!(asked, 1, "Plex isn't asked for its titles again");
}

/// One an earlier version left half made as the move halted, noted so, is
/// found by its title and given the rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_playlist_an_earlier_version_left_half_made_is_filled() {
    let fake = FakePlex::start().await;
    let (s, [up, arrival, alien, heat]) = four_films(&fake).await;
    fake.add_playlist(FakePlaylist {
        person: "1".into(),
        rating_key: "602".into(),
        title: "Films".into(),
        kind: "video".into(),
        content: None,
        items: ["112", "101", "113", "111"].map(str::to_owned).to_vec(),
    });
    s.halted_with_made(&fake, "playlists").await;
    s.execute(
        "DELETE FROM playlist_entries WHERE position > 2;
         UPDATE moving_in_brought SET target = NULL,
             value = json_set(value, '$.done', json('false'), '$.outcome.playlist', NULL)
         WHERE plex_key = '1:602';",
    )
    .await;
    let care = s.care().await;
    assert_eq!(s.playlist(s.profile, "Films").await.1, [up, arrival, alien, heat]);
    let films = care.playlists.iter().find(|p| p.plex_key == "602").unwrap();
    assert_eq!((films.how, films.works, films.not_found), (moving_in::BroughtAs::FoundAgain, 4, 0));
}

impl Server {
    /// Lets Plex's held answer go, and runs `sql` once the move has done all
    /// it does before it next writes, and can only wait.
    async fn as_it_writes(&self, fake: &FakePlex, sql: &'static str) {
        let mut tx = self.db.write().await.unwrap();
        fake.hold_path(None);
        while self.db.waiting_to_write() == 0 {
            tokio::task::yield_now().await;
        }
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }
}

/// A title merged into its duplicate in the instant its playlist is made is
/// left out of it alone, and of one found again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_merged_as_its_playlist_is_made_is_left_out_alone() {
    for here_already in [false, true] {
        let fake = FakePlex::start().await;
        plex(&fake);
        favorites_and_evening(&fake);
        let s = server(&fake).await;
        if here_already {
            s.catalog.add_playlist(&catalog::Access::everything(), s.profile, "Evening", None, &[]).await.unwrap();
        }
        fake.hold_path(Some("playlists/601/items"));
        s.begin(&fake, without_sam()).await;
        s.asked_held(&fake).await;
        s.as_it_writes(&fake, EPISODE_MERGED).await;
        let care = s.care().await;
        let brought = &care.playlists[0];
        assert_eq!((brought.works, brought.not_found, &brought.problem), (1, 1, &None), "{brought:?}");
        assert_eq!(s.playlist(s.profile, "Evening").await.1, [s.arrival], "{brought:?}");
    }
}

/// A playlist whose titles Plex refuses isn't made empty: it stays behind,
/// saying so, unless it's smart and its rule alone makes it. One already
/// here is left as it is, saying so too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_playlist_plex_wont_list_stays_behind() {
    let fake = FakePlex::start().await;
    plex(&fake);
    favorites_and_evening(&fake);
    for (key, title, filter) in
        [("605", "Not seen yet", "type=1&unwatched=1"), ("606", "The T films", "type=1&title%3C=The")]
    {
        fake.add_playlist(FakePlaylist {
            person: "1".into(),
            rating_key: key.into(),
            title: title.into(),
            kind: "video".into(),
            content: Some(format!("/library/sections/1/all?{filter}")),
            items: vec!["101".into()],
        });
    }
    for key in ["601", "605", "606"] {
        fake.refuse_collections(key);
    }
    let s = server(&fake).await;
    s.begin(&fake, without_sam()).await;
    let care = s.care().await;
    let how: Vec<_> = care.playlists.iter().map(|p| (p.title.as_str(), p.how, p.problem.as_deref())).collect();
    use moving_in::BroughtAs::{FoundAgain, NotMade, Smart};
    let unreadable = Some("plex_unreadable");
    assert_eq!(
        how,
        [("Evening", NotMade, unreadable), ("Not seen yet", Smart, None), ("The T films", NotMade, unreadable)]
    );
    let here = s.catalog.playlists(s.profile).await.unwrap();
    assert_eq!(here.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Not seen yet"]);

    let everything = catalog::Access::everything();
    let evening = s.catalog.add_playlist(&everything, s.profile, "Evening", None, &[s.arrival]).await.unwrap();
    s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
    let care = s.care().await;
    let brought = &care.playlists[0];
    assert_eq!((brought.playlist, brought.how), (Some(evening.id), FoundAgain));
    assert_eq!(brought.problem.as_deref(), unreadable);
    assert_eq!(s.playlist(s.profile, "Evening").await.1, [s.arrival]);
    let smart = &care.playlists[1];
    assert_eq!((smart.how, &smart.problem), (FoundAgain, &None), "it needs no titles");
}

/// The edits of a title merged into its duplicate once found stay behind,
/// rather than going over the duplicate's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merged_titles_edits_dont_replace_its_duplicates() {
    let fake = FakePlex::start().await;
    let (s, [_, arrival, ..]) = four_films(&fake).await;
    for (key, name) in [("101", "Arrival (ours)"), ("112", "Up (ours)")] {
        fake.set_extra(key, serde_json::json!({ "title": name, "Field": [{ "name": "title", "locked": true }] }));
    }
    fake.hold_path(Some("library/collections/501/thumb/1"));
    s.begin(&fake, without_sam()).await;
    s.asked_held(&fake).await;
    s.execute(UP_MERGED).await;
    fake.hold_path(None);
    s.care().await;
    let titles: Vec<String> =
        sqlx::query_scalar("SELECT title FROM works WHERE id = ?1").bind(arrival).fetch_all(s.db.read()).await.unwrap();
    assert_eq!(titles, ["Arrival (ours)"]);
}

/// What each person watched of a title follows it into its duplicate,
/// merged once the move found it: before anything's brought to it, or
/// between one person's and the next's. Their plays do too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_was_watched_of_a_merged_title_follows_it() {
    let found = "AFTER UPDATE OF found ON moving_in_titles WHEN NEW.rating_key = '112' AND NEW.found = 'found'";
    let alexs_brought = "AFTER UPDATE OF brought ON moving_in_states WHEN NEW.person = '1' AND NEW.rating_key = '101'";
    for when in [found, alexs_brought] {
        let fake = FakePlex::start().await;
        let (s, [_, arrival, ..]) = four_films(&fake).await;
        fake.watched(
            "2",
            "112",
            FakeState { views: 3, last_viewed: Some(1_789_000_000), rating: Some(6.0), ..FakeState::default() },
        );
        fake.add_play(FakePlay {
            id: 21,
            account: 2,
            rating_key: "112".into(),
            section: "1".into(),
            viewed_at: 1_789_000_000,
            device: 1,
        });
        s.execute_made(format!("CREATE TRIGGER merges {when} BEGIN {UP_MERGED} END")).await;
        s.begin(&fake, without_sam()).await;
        let run = s.until(MoveStateName::Finished).await.run.unwrap();
        assert_eq!(s.count("SELECT COUNT(*) FROM works WHERE title = 'Up'").await, 0, "merged {when}");

        let (robin, _) = s.profile_named("Robin").await.unwrap();
        assert_eq!(s.watched(robin, arrival).await, Some((true, 3)), "merged {when}");
        assert_eq!(s.watched(s.profile, arrival).await, Some((true, 1)), "Alex's own, merged {when}");
        let rating: i64 = sqlx::query_scalar("SELECT rating FROM work_states WHERE profile_id = ?1 AND work_id = ?2")
            .bind(robin)
            .bind(arrival)
            .fetch_one(s.db.read())
            .await
            .unwrap();
        assert_eq!(rating, 8, "Arrival's own on Plex, not Up's, merged {when}");
        assert_eq!(s.plays_of(robin).await, [(arrival, 1_789_000_000_000)], "merged {when}");
        let robins = run.progress.people.iter().find(|p| p.name == "Robin").unwrap();
        assert_eq!((robins.watched, robins.plays, robins.plays_not_found), (1, 1, 0), "merged {when}");
    }
}

/// So do its plays, merged in the instant they're written; and moving in
/// again counts none of what came twice, nor puts Plex's back over what was
/// done here since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_merged_as_its_plays_are_written_takes_them_along_once() {
    let fake = FakePlex::start().await;
    let (s, [_, arrival, ..]) = four_films(&fake).await;
    let play = |id: i64, rating_key: &str, viewed_at: i64| FakePlay {
        id,
        account: 1,
        rating_key: rating_key.into(),
        section: "1".into(),
        viewed_at,
        device: 1,
    };
    fake.add_play(play(11, "112", 1_789_000_000));
    fake.add_play(play(12, "101", 1_790_000_000));
    fake.hold_path(Some("status/sessions/history/all"));
    s.begin(&fake, without_sam()).await;
    s.asked_held(&fake).await;
    s.as_it_writes(&fake, UP_MERGED).await;
    s.care().await;
    let plays = [(arrival, 1_789_000_000_000), (arrival, 1_790_000_000_000)];
    assert_eq!(s.plays_of(s.profile).await, plays);

    // Since then Up is watched on Plex too, and Arrival again here.
    fake.watched(
        "1",
        "112",
        FakeState { views: 4, last_viewed: Some(1_789_000_000), offset: Some(600_000), ..FakeState::default() },
    );
    let here = "UPDATE work_states SET times_watched = 2, last_watched = 1794000000000 WHERE watched = 1";
    s.execute(here).await;
    for _ in 0..2 {
        s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
        let run = s.until(MoveStateName::Finished).await.run.unwrap();
        assert_eq!(s.plays_of(s.profile).await, plays, "none twice");
        assert_eq!(s.watched(s.profile, arrival).await, Some((true, 2)), "as it was here");
        assert_eq!(s.count("SELECT last_watched FROM work_states WHERE watched = 1").await, 1_794_000_000_000);
        let alex = run.progress.people.iter().find(|p| p.name == "Alex").unwrap();
        assert_eq!((alex.plays, alex.plays_not_found), (2, 0));
        // Its place, from before it was watched here, is held.
        let progress = s.catalog.people_data(s.profile, &[arrival]).await.unwrap();
        assert!(progress[&arrival].resume.is_none(), "{:?}", progress[&arrival].resume);
    }
}

/// A nearly full collection found again takes what it has room for, in
/// Plex's order, and the report counts only what it holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_nearly_full_collection_found_again_takes_what_fits() {
    let fake = FakePlex::start().await;
    let (s, [up, arrival, _, heat]) = four_films(&fake).await;
    let favorites = s.add_favorites(&[heat]).await;
    // All but two of what it may hold.
    s.execute_made(format!(
        "WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < {})
         INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
         SELECT randomblob(16), 'movie', (SELECT id FROM works WHERE title = 'Heat'), 'en', 'Filler', 'filler',
                'provider', 0 FROM n",
        catalog::COLLECTION_WORKS_AT_MOST - 3
    ))
    .await;
    s.execute(
        "INSERT INTO collection_works (collection_id, work_id, position, source)
         SELECT (SELECT id FROM collections WHERE title = 'Favorites'), id, 1, 'owner' FROM works WHERE title = 'Filler'",
    )
    .await;
    for request in [without_sam(), StartRequest { again: true, ..without_sam() }] {
        s.begin(&fake, request).await;
        let care = s.care().await;
        let brought = &care.collections[0];
        assert_eq!(s.favorites().await, (favorites, vec![heat, up, arrival]), "{brought:?}");
        assert_eq!(brought.how, moving_in::BroughtAs::FoundAgain);
        // Alien is here, but not in it.
        assert_eq!((brought.works, brought.not_found), (3, 0));
        assert_eq!(brought.problem.as_deref(), Some("catalog.collections.tooManyWorks"));
    }
}

/// Alex's playlist Films on Plex.
fn films_playlist(items: Vec<String>) -> FakePlaylist {
    FakePlaylist {
        person: "1".into(),
        rating_key: "602".into(),
        title: "Films".into(),
        kind: "video".into(),
        content: None,
        items,
    }
}

const FULL_PLAYLIST: Option<&str> = Some("catalog.playlists.tooManyEntries");

/// A nearly full playlist found again takes what it has room for, in Plex's
/// order; the report counts only what it holds, says it's full, and the
/// move goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_nearly_full_playlist_found_again_takes_what_fits() {
    let fake = FakePlex::start().await;
    let (s, [up, arrival, _, heat]) = four_films(&fake).await;
    fake.add_playlist(films_playlist(["112", "101", "113", "111"].map(str::to_owned).to_vec()));
    s.catalog.add_playlist(&catalog::Access::everything(), s.profile, "Films", None, &[heat]).await.unwrap();
    // All but two of what it may hold.
    let most = catalog::ENTRIES_AT_MOST;
    s.execute_made(format!(
        "WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < {})
         INSERT INTO playlist_entries (id, playlist_id, work_id, position)
         SELECT randomblob(16), playlist_id, work_id, -n FROM n, (SELECT * FROM playlist_entries LIMIT 1)",
        most - 3
    ))
    .await;
    for request in [without_sam(), StartRequest { again: true, ..without_sam() }] {
        s.begin(&fake, request).await;
        let care = s.care().await;
        let brought = &care.playlists[0];
        let held = s.playlist(s.profile, "Films").await.1;
        assert_eq!((held.len(), &held[most - 3..]), (most, &[heat, up, arrival][..]), "{brought:?}");
        // Alien is here, but not in it.
        assert_eq!((brought.works, brought.not_found, brought.problem.as_deref()), (3, 0, FULL_PLAYLIST));
    }
}

/// So does a new one Plex has more in than any holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_playlist_with_more_than_it_may_hold_takes_what_fits() {
    let fake = FakePlex::start().await;
    let (s, [up, ..]) = four_films(&fake).await;
    let most = catalog::ENTRIES_AT_MOST;
    fake.add_playlist(films_playlist(vec!["112".to_owned(); most + 1]));
    s.begin(&fake, without_sam()).await;
    let care = s.care().await;
    let brought = &care.playlists[0];
    assert_eq!(s.playlist(s.profile, "Films").await.1, vec![up; most]);
    assert_eq!((brought.works, brought.not_found, brought.problem.as_deref()), (most as u64, 0, FULL_PLAYLIST));
}

/// A smart collection or playlist on Plex made from a collection that's a
/// smart one here, already or by the time it's written, comes as Plex lists
/// it: a rule here can't use a smart one, and would find nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_smart_list_made_from_one_thats_smart_here_comes_as_listed() {
    use moving_in::BroughtAs::{AsListed, Smart};
    let made_smart = "UPDATE collections SET kind = 'smart', rule = '{\"version\":1,\"kind\":\"movie\"}' \
                      WHERE title = 'Best'";
    let from_best = "/library/sections/1/all?type=1&collection=55";
    for (already, held) in
        [(true, None), (false, Some("library/collections/505/thumb/1")), (false, Some("playlists/602/items"))]
    {
        let fake = FakePlex::start().await;
        plex(&fake);
        fake.set_extra("101", serde_json::json!({ "Collection": [{ "id": 55, "tag": "Best" }] }));
        fake.add_picture("/library/collections/505/thumb/1", picture());
        fake.add_collection(FakeCollection {
            section: "1".into(),
            rating_key: "505".into(),
            title: "Of the best".into(),
            content: Some(from_best.into()),
            items: vec!["101".into()],
            extra: serde_json::json!({
                "thumb": "/library/collections/505/thumb/1", "Field": [{ "name": "thumb", "locked": true }],
            }),
        });
        fake.add_playlist(FakePlaylist { content: Some(from_best.into()), ..films_playlist(vec!["101".into()]) });
        let s = server(&fake).await;
        // Films is then the only library of its kind, so a rule can be kept.
        s.execute("DELETE FROM libraries WHERE name = 'Home videos'").await;
        let new = catalog::NewCollection {
            library: s.library_named("Films").await,
            title: "Best".into(),
            summary: None,
            rule: None,
            works: vec![s.arrival],
            builtin: None,
            kept_by: None,
        };
        s.catalog.add_collection(new).await.unwrap();
        if already {
            s.execute(made_smart).await;
        }
        fake.hold_path(held);
        s.begin(&fake, without_sam()).await;
        if held.is_some() {
            s.asked_held(&fake).await;
            s.as_it_writes(&fake, made_smart).await;
        }
        let care = s.care().await;
        let (collection, playlist) = (&care.collections[0], &care.playlists[0]);
        // Made before its playlist's turn, the collection was a rule's then.
        let how = if held == Some("playlists/602/items") { Smart } else { AsListed };
        assert_eq!((collection.how, collection.works), (how, 1), "{held:?}: {collection:?}");
        assert_eq!((playlist.how, playlist.works, &playlist.problem), (AsListed, 1, &None), "{held:?}: {playlist:?}");
        assert_eq!(s.playlist(s.profile, "Films").await.1, [s.arrival], "{held:?}");
    }
}

/// A list an earlier move brought that a smart collection or playlist here
/// is made from stays a list when its filter translates later, and gets the
/// titles it lacks; once neither names it, the next move makes it smart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_list_a_smart_one_names_stays_one_and_is_still_filled() {
    for by_playlist in [false, true] {
        let fake = FakePlex::start().await;
        let (s, [_, arrival, _, heat]) = four_films(&fake).await;
        t_films(&fake);
        s.begin(&fake, without_sam()).await;
        let care = s.care().await;
        let the_t = care.collections.iter().find(|c| c.plex_key == "503").unwrap();
        assert_eq!(the_t.how, moving_in::BroughtAs::AsListed);
        let list = the_t.collection.unwrap();
        let named = serde_json::json!({ "version": 1, "kind": "movie", "match": { "all": [
            { "field": "collection", "op": "is", "values": [list.to_string()] }
        ] } });
        let rule = catalog::SmartRule::parse(&named).unwrap();
        let everything = catalog::Access::everything();
        let library = s.library_named("Films").await;
        let user = if by_playlist {
            s.catalog.add_playlist(&everything, s.profile, "Of these", Some(&rule), &[]).await.unwrap().id
        } else {
            let new = catalog::NewCollection {
                library,
                title: "Of these".into(),
                summary: None,
                rule: Some(rule.clone()),
                works: Vec::new(),
                builtin: None,
                kept_by: None,
            };
            s.catalog.add_collection(new).await.unwrap().id
        };
        let found = async || {
            let scope = catalog::RuleScope::Library(library);
            let found = s.catalog.evaluate_rule(&everything, s.profile, &rule, scope, 0, 10).await.unwrap();
            found.items.iter().map(|w| w.id).collect::<Vec<_>>()
        };
        assert_eq!(found().await, [arrival]);

        // Its filter translates now, and it holds one more on Plex.
        fake.change_collection("503", |c| {
            c.content = Some("/library/sections/1/all?type=1&year=2016".into());
            c.items.push("111".into());
        });
        for named in [true, false] {
            if !named {
                match by_playlist {
                    true => assert!(s.catalog.remove_playlist(s.profile, user).await.unwrap()),
                    false => assert!(s.catalog.remove_collection(user).await.unwrap()),
                }
            }
            s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
            let care = s.care().await;
            let brought = care.collections.iter().find(|c| c.plex_key == "503").unwrap();
            let now = s.catalog.collection(list).await.unwrap().unwrap();
            if named {
                assert_eq!(now.kind, catalog::CollectionKind::Manual, "{brought:?}");
                assert_eq!((brought.how, brought.made_smart), (moving_in::BroughtAs::FoundAgain, false));
                assert_eq!((brought.works, &brought.problem), (2, &None));
                assert_eq!(s.works_of(&now).await, [arrival, heat]);
                assert_eq!(found().await, [arrival, heat], "the smart one still finds them");
            } else {
                assert_eq!((now.kind, brought.made_smart), (catalog::CollectionKind::Smart, true), "{brought:?}");
            }
        }
    }
}

/// A show is found by any of its episodes, so one merged into its duplicate
/// once found doesn't leave its show out of a collection, nor does the whole
/// show merged into another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_show_whose_episode_found_first_was_merged_is_in_its_collection() {
    // As a merge leaves them: the copies are the other's.
    let one = "UPDATE copies SET work_id = (SELECT id FROM works WHERE kind = 'episode' AND \"index\" = 2)
         WHERE work_id = (SELECT id FROM works WHERE kind = 'episode' AND \"index\" = 1);
         DELETE FROM works WHERE kind = 'episode' AND \"index\" = 1;";
    let all = "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, origin, seq)
         VALUES (x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1', 'show', NULL, x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1', 'en', 'Severance', 'severance', 'provider', 0),
                (x'a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2', 'season', x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1', x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1', 'en', '', '', 'provider', 0),
                (x'a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3', 'episode', x'a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2', x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1', 'en', '', '', 'provider', 0);
         INSERT OR REPLACE INTO library_works (library_id, work_id, root_id, parent_id, kind, copies, reachable)
         SELECT l.id, w.id, w.root_id, w.parent_id, w.kind, 1, 1 FROM libraries l, works w
         WHERE l.name = 'TV' AND w.root_id = x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1';
         UPDATE copies SET work_id = x'a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3a3' WHERE work_id IN (SELECT id FROM works WHERE kind = 'episode');
         DELETE FROM works WHERE kind = 'episode' AND root_id <> x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1';
         DELETE FROM works WHERE kind = 'season' AND root_id <> x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1';
         DELETE FROM works WHERE kind = 'show' AND root_id <> x'a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1';";
    for merged in [one, all] {
        let fake = FakePlex::start().await;
        plex(&fake);
        let s = server(&fake).await;
        std::fs::write(s.media.path().join("TV/Severance/Season 01/Severance - S01E02.mkv"), b"half").unwrap();
        fake.add_title(FakeTitle {
            show: Some("201".to_owned()),
            season: Some(1),
            episode: Some(2),
            ..title(
                "2",
                "204",
                4,
                "Half Loop",
                "tvdb://8573282",
                Some(("/plex/media/TV/Severance/Season 01/Severance - S01E02.mkv", 4)),
            )
        });
        fake.add_collection(FakeCollection {
            section: "2".into(),
            rating_key: "504".into(),
            title: "Offices".into(),
            items: vec!["201".into()],
            ..FakeCollection::default()
        });
        fake.hold_path(Some("status/sessions/history/all"));
        s.begin(&fake, without_sam()).await;
        s.asked_held(&fake).await;
        s.execute(merged).await;
        fake.hold_path(None);
        let care = s.care().await;
        let brought = &care.collections[0];
        assert_eq!((brought.works, brought.not_found), (1, 0), "{brought:?}");
        let show: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM works WHERE kind = 'show'").fetch_all(s.db.read()).await.unwrap();
        let offices = s.collections(s.library_named("TV").await).await.remove(0);
        assert_eq!(s.works_of(&offices).await, show);
    }
}

/// A smart collection of Films the server can't translate, with a poster
/// chosen on Plex.
fn t_films(fake: &FakePlex) {
    fake.add_picture("/library/collections/503/thumb/1", picture());
    fake.add_collection(FakeCollection {
        section: "1".into(),
        rating_key: "503".into(),
        title: "The T films".into(),
        content: Some("/library/sections/1/all?type=1&title%3C=The".into()),
        items: vec!["101".into()],
        extra: serde_json::json!({
            "thumb": "/library/collections/503/thumb/1", "Field": [{ "name": "thumb", "locked": true }],
        }),
    });
}

/// A new collection is made whole, once Plex has given all it takes: until
/// then there's none to change or delete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_collection_waiting_for_its_poster_isnt_here_yet() {
    let fake = FakePlex::start().await;
    plex(&fake);
    t_films(&fake);
    let s = server(&fake).await;
    fake.hold_path(Some("library/collections/503/thumb/1"));
    s.begin(&fake, without_sam()).await;
    s.asked_held(&fake).await;
    let films = s.library_named("Films").await;
    assert_eq!(s.collections(films).await, []);
    fake.hold_path(None);
    assert_eq!(s.care().await.collections[0].how, moving_in::BroughtAs::AsListed);
    let made = s.collections(films).await.remove(0);
    assert_eq!(s.works_of(&made).await, [s.arrival]);
}

/// A change made here while the move waits for a collection's poster is the
/// owner's: a later move doesn't take it for its own, and leaves the
/// collection a list (moving-in.md#smart-collections-and-playlists).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_collection_changed_as_its_poster_is_waited_for_stays_so() {
    for changed in [true, false] {
        let fake = FakePlex::start().await;
        plex(&fake);
        t_films(&fake);
        let s = server(&fake).await;
        s.begin(&fake, without_sam()).await;
        let made = s.care().await.collections[0].collection.unwrap();

        fake.hold_path(Some("library/collections/503/thumb/1"));
        s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
        s.asked_held(&fake).await;
        if changed {
            let change = catalog::CollectionChange { summary: Some(Some("Ours".into())), ..Default::default() };
            s.catalog.change_collection(made, change).await.unwrap();
        }
        fake.hold_path(None);
        s.care().await;

        fake.change_collection("503", |c| c.content = Some("/library/sections/1/all?type=1&year=2016".into()));
        s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
        let care = s.care().await;
        assert_eq!(care.collections[0].made_smart, !changed, "{:?}", care.collections[0]);
        let now = s.catalog.collection(made).await.unwrap().unwrap();
        assert_eq!(now.kind == catalog::CollectionKind::Manual, changed);
        if changed {
            assert_eq!(s.works_of(&now).await, [s.arrival]);
        }
    }
}

/// One a tool takes over while its poster is waited for is the tool's, and
/// isn't made smart.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_collection_a_tool_takes_over_as_its_poster_is_waited_for_stays_so() {
    let fake = FakePlex::start().await;
    plex(&fake);
    t_films(&fake);
    let s = server(&fake).await;
    s.begin(&fake, without_sam()).await;
    let made = s.care().await.collections[0].collection.unwrap();
    fake.change_collection("503", |c| c.content = Some("/library/sections/1/all?type=1&year=2016".into()));
    fake.hold_path(Some("library/collections/503/thumb/1"));
    s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
    s.asked_held(&fake).await;
    // It names what the collection holds already, which adds none.
    let tool = Some((Uuid::from_u128(7), "A tool".to_owned()));
    assert_eq!(s.catalog.add_to_collection(made, &[s.arrival], tool).await.unwrap(), Some(0));
    fake.hold_path(None);
    let care = s.care().await;
    assert!(!care.collections[0].made_smart, "{:?}", care.collections[0]);
    let now = s.catalog.collection(made).await.unwrap().unwrap();
    assert_eq!((now.kind, s.works_of(&now).await), (catalog::CollectionKind::Manual, vec![s.arrival]));
}

/// A collection deleted here while it's being filled is said to be removed,
/// and stays so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_collection_deleted_as_its_filled_stays_removed() {
    let fake = FakePlex::start().await;
    let (s, _) = four_films(&fake).await;
    let favorites = s.add_favorites(&[]).await;
    fake.hold_path(Some("library/collections/501/thumb/1"));
    s.begin(&fake, without_sam()).await;
    s.asked_held(&fake).await;
    assert!(s.catalog.remove_collection(favorites).await.unwrap());
    fake.hold_path(None);
    let films = s.library_named("Films").await;
    for again in [false, true] {
        if again {
            s.begin(&fake, StartRequest { again: true, ..without_sam() }).await;
        }
        let run = s.until(MoveStateName::Finished).await.run.unwrap();
        let brought = &run.progress.care.collections[0];
        assert_eq!((brought.collection, brought.how), (None, moving_in::BroughtAs::RemovedHere), "again: {again}");
        assert_eq!(run.progress.libraries.iter().map(|l| l.collections).sum::<u64>(), 0);
        assert_eq!(s.collections(films).await, []);
    }
}

/// One deleted before the library's rows are arranged doesn't keep the
/// others off them, nor undo what was arranged here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_collection_deleted_before_the_rows_leaves_the_others_on_them() {
    let fake = FakePlex::start().await;
    plex(&fake);
    for (key, title) in [("501", "First"), ("502", "Second")] {
        fake.add_collection(FakeCollection {
            section: "1".into(),
            rating_key: key.into(),
            title: title.into(),
            items: vec!["101".into()],
            ..FakeCollection::default()
        });
        fake.add_hub(
            "1",
            serde_json::json!({
                "identifier": format!("custom.collection.1.{key}"), "promotedToRecommended": 1, "promotedToOwnHome": 1,
            }),
        );
    }
    let s = server(&fake).await;
    fake.hold_path(Some("hubs/sections/1/manage"));
    s.begin(&fake, without_sam()).await;
    s.asked_held(&fake).await;
    let films = s.library_named("Films").await;
    let [first, second] = &s.collections(films).await[..] else { panic!("two") };
    s.catalog.remove_collection(first.id).await.unwrap();
    fake.hold_path(None);
    let care = s.care().await;
    assert_eq!(
        (care.collections[0].rows.len(), &care.collections[1].rows[..]),
        (0, &["library", "home"].map(str::to_owned)[..])
    );
    for place in [catalog::RowPlace::Library(films), catalog::RowPlace::Home] {
        let row = s.catalog.row_collections(place).await.unwrap();
        assert_eq!(row.last().map(|c| c.id), Some(second.id), "{place:?}");
    }
}

/// A collection made before the move halted gives way to the box set that
/// stands for it by the time the move goes on, unless it was changed here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_collection_made_before_a_halt_gives_way_to_its_box_set() {
    for changed in [None, Some("title"), Some("row"), Some("rule")] {
        let fake = FakePlex::start().await;
        let (s, films) = four_films(&fake).await;
        fake.busy_item("slow");
        fake.add_collection(FakeCollection {
            section: "1".into(),
            rating_key: "502".into(),
            title: "Second".into(),
            items: vec!["101".into()],
            extra: serde_json::json!({
                "thumb": "/library/metadata/slow", "Field": [{ "name": "thumb", "locked": true }],
            }),
            ..FakeCollection::default()
        });
        s.begin(&fake, without_sam()).await;
        s.until(MoveStateName::WaitingForPlex).await;
        let library = s.library_named("Films").await;
        let favorites = s.collections(library).await.into_iter().find(|c| c.title == "Favorites").unwrap();
        assert_eq!(s.works_of(&favorites).await, films);
        s.clock.advance(Duration::from_secs(1));
        match changed {
            Some("title") => {
                let change = catalog::CollectionChange { title: Some("Ours".into()), ..Default::default() };
                s.catalog.change_collection(favorites.id, change).await.unwrap();
            }
            Some("row") => assert!(s.catalog.set_rows(catalog::RowPlace::Home, &[favorites.id]).await.unwrap()),
            // A smart playlist lists what's in it.
            Some(_) => {
                let named = serde_json::json!({ "version": 1, "kind": "movie", "match": { "all": [
                    { "field": "collection", "op": "is", "values": [favorites.id.to_string()] }
                ] } });
                let rule = catalog::SmartRule::parse(&named).unwrap();
                let everything = catalog::Access::everything();
                s.catalog.add_playlist(&everything, s.profile, "Of these", Some(&rule), &[]).await.unwrap();
            }
            None => {}
        }
        s.execute(
            "INSERT INTO box_sets (id, provider, provider_id, name, sort_name, created, seq)
             VALUES (x'0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b', 'tmdb', '7', 'The set', 'set', 0, 0);
             INSERT OR REPLACE INTO work_box_sets (work_id, provider, value, title)
             SELECT id, 'tmdb', '7', 'The set' FROM works WHERE kind = 'movie' AND title <> 'Dune';",
        )
        .await;
        fake.free_items();
        let care = s.care().await;
        let brought = &care.collections[0];
        let kept = s.catalog.collection(favorites.id).await.unwrap().is_some();
        use moving_in::BroughtAs::{BoxSet, Manual};
        match changed {
            None => assert_eq!((brought.how, brought.collection, kept), (BoxSet, None, false)),
            Some(what) => {
                assert_eq!((brought.how, brought.collection, kept), (Manual, Some(favorites.id), true), "{what}");
            }
        }
        assert_eq!(s.collections(library).await.len(), if kept { 2 } else { 1 });
    }
}

/// What Plex refuses (a 403) to a token it takes for the rest stays
/// behind, saying so, and the move goes on: only a refused sign-in (a
/// 401) waits for one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_plex_refuses_stays_behind_without_a_sign_in() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.refuse_collections("1");
    fake.refuse_section("2");
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    let done = s.until(MoveStateName::Finished).await.run.unwrap();
    let tv = done.progress.libraries.iter().find(|l| l.section == "2").unwrap();
    assert_eq!(tv.problem.as_deref(), Some("plex_unreadable"));
    assert!(s.collections(s.library_named("Films").await).await.is_empty(), "Films' collections stay behind");
    assert_eq!(done.progress.care.problems, ["collections_unread"], "and it's said");
    assert_eq!(s.watched(s.profile, s.arrival).await, Some((true, 1)), "the rest came");
}

/// A collection whose titles Plex refuses isn't made empty: it stays
/// behind, saying so, unless it's smart and its rule alone makes it. One
/// already here is found again all the same.
#[tokio::test]
async fn a_collection_plex_wont_list_stays_behind() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.refuse_collections("502");
    fake.refuse_collections("503");
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    let done = s.until(MoveStateName::Finished).await.run.unwrap();
    let outcome = |key: &str| done.progress.care.collections.iter().find(|c| c.plex_key == key).unwrap().clone();
    // Its rule translates: made from it, unchecked against Plex's list.
    let science = outcome("502");
    assert_eq!(science.how, moving_in::BroughtAs::Smart, "{science:?}");
    assert!(science.collection.is_some() && science.problem.is_none() && science.differs.is_none(), "{science:?}");
    // Its rule doesn't: as Plex lists it, which Plex won't say.
    let t_films = outcome("503");
    assert_eq!(t_films.how, moving_in::BroughtAs::NotMade);
    assert_eq!(t_films.problem.as_deref(), Some("plex_unreadable"));
    let titles = async || -> Vec<String> {
        s.collections(s.library_named("Films").await).await.into_iter().map(|c| c.title).collect()
    };
    let made = titles().await;
    assert!(made.iter().any(|t| t == "Science fiction"), "{made:?}");
    assert!(!made.iter().any(|t| t == "The T films"), "{made:?}");
    assert!(made.iter().any(|t| t == "Favorites"), "{made:?}");

    // Moving in again with Favorites' titles refused: found again.
    fake.refuse_collections("501");
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    let again = s.until(MoveStateName::Finished).await.run.unwrap();
    let favorites = again.progress.care.collections.iter().find(|c| c.plex_key == "501").unwrap();
    assert_eq!(favorites.how, moving_in::BroughtAs::FoundAgain, "{favorites:?}");
    assert_eq!(favorites.problem.as_deref(), Some("plex_unreadable"), "its titles unchecked");
}

/// A stopped move picked up with a protected Home user's PIN typed again
/// goes back to reading for their history, from any later step: here
/// finding, stopped while it waited for a scan.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pin_typed_again_reads_their_history_from_a_later_step() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let hold = Arc::new(Hold { gate: Semaphore::new(0), entered: AtomicBool::new(false) });
    let looked: moving_in::OnLooked = Arc::new(|| Box::pin(async {}));
    let s = server_with(&fake, Some((hold.clone(), looked))).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let sam = |pin: Option<&str>| StartRequest {
        again: pin.is_some(),
        people: vec![PersonRequest {
            plex_user: "3".into(),
            becomes: Becomes::Profile,
            profile: None,
            pin: pin.map(str::to_owned),
        }],
        ..StartRequest::default()
    };
    let id = s.moving_in.start(s.account, s.profile, sam(None)).await.unwrap();
    // At finding, waiting for the TV library's scan, held.
    let mut at = None;
    for _ in 0..400 {
        at = s.moving_in.state().await.unwrap().run.map(|r| r.step);
        if at.as_deref() == Some("finding") {
            break;
        }
        // Plex is asked at most so often, by the clock; finding waits for
        // the scan far longer than this moves it.
        s.clock.advance(Duration::from_secs(1));
        s.jobs.wake();
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(at.as_deref(), Some("finding"));
    s.moving_in.stop_run(id).await.unwrap();
    let stopped = s.until(MoveStateName::Stopped).await.run.unwrap();
    let person = |progress: &moving_in::Progress| progress.people.iter().find(|p| p.plex_user == "3").unwrap().clone();
    assert_eq!(person(&stopped.progress).why.as_deref(), Some("needs_pin"));
    let (sam_profile, _) = s.profile_named("Sam").await.unwrap();

    s.signed_in(&fake).await;
    // Back to reading: their history, read only there, comes.
    assert_eq!(s.moving_in.start(s.account, s.profile, sam(Some(SAM_PIN))).await.unwrap(), id, "picked up");
    hold.gate.add_permits(100);
    let picked_up = s.until(MoveStateName::Finished).await.run.unwrap();
    let sam_now = person(&picked_up.progress);
    assert!(sam_now.why.is_none(), "{sam_now:?}");
    assert_eq!(sam_now.pin, Some(moving_in::PinOutcome::Kept));
    assert_eq!(s.watched(sam_profile, s.arrival).await, Some((true, 2)), "their history came");
}

/// A title opened as a move runs is matched on its own: finding waits for
/// that job too, as for its library's, before it calls a title not found.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finding_waits_for_a_title_matched_on_its_own() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let hold = Arc::new(Hold { gate: Semaphore::new(Semaphore::MAX_PERMITS), entered: AtomicBool::new(false) });
    let looking = Arc::new(AtomicBool::new(false));
    let release = Arc::new(Semaphore::new(0));
    let looked: moving_in::OnLooked = Arc::new({
        let (looking, release) = (looking.clone(), release.clone());
        move || {
            let (looking, release) = (looking.clone(), release.clone());
            Box::pin(async move {
                if !looking.swap(true, Ordering::SeqCst) {
                    let _go = release.acquire().await.unwrap();
                }
            })
        }
    });
    let s = server_with(&fake, Some((hold, looked))).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, StartRequest::default()).await.unwrap();
    let step = async |until: &dyn Fn(&moving_in::RunInfo) -> bool| {
        for _ in 0..800 {
            let run = s.moving_in.state().await.unwrap().run.unwrap();
            if until(&run) {
                return run;
            }
            s.clock.advance(Duration::from_secs(1));
            s.jobs.wake();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("it never came to it");
    };
    let run = step(&|_| looking.load(Ordering::SeqCst)).await;
    let library = run.progress.libraries.iter().find_map(|l| l.library).unwrap();
    // No part of this server runs it: it stays in the queue.
    let opened = format!("{library}/{}", Uuid::from_u128(97));
    s.jobs.queue("metadata.match", &opened, jobs::Class::Waiting, false).await.unwrap();
    // The scans are done: only the match is left to wait for.
    for _ in 0..400 {
        if !s.jobs.list(100).await.unwrap().iter().any(|j| j.kind == scan::SCAN_LOCATION) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    release.add_permits(1);
    let waiting = step(&|run| run.progress.waiting.as_deref() == Some("files")).await;
    assert_eq!(waiting.step, "finding");
    let job = s.jobs.list(100).await.unwrap().into_iter().find(|j| j.subject == opened).unwrap();
    s.jobs.cancel(job.id).await.unwrap();
    s.until(MoveStateName::Finished).await;
}

/// A move stopped while its job is in the middle of a step, and picked up
/// with a PIN before that job has ended the step: the job writes nothing
/// more of the run, so the move goes on from where picking up put it (back
/// to reading), not from where the stopped job was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_picked_up_before_its_stopped_job_ends_goes_on_from_the_pick_up() {
    let fake = FakePlex::start().await;
    plex(&fake);
    // Scans run as they come; the first look of `finding` holds its job.
    let hold = Arc::new(Hold { gate: Semaphore::new(Semaphore::MAX_PERMITS), entered: AtomicBool::new(false) });
    let looking = Arc::new(AtomicBool::new(false));
    let release = Arc::new(Semaphore::new(0));
    let looked: moving_in::OnLooked = Arc::new({
        let (looking, release) = (looking.clone(), release.clone());
        move || {
            let (looking, release) = (looking.clone(), release.clone());
            Box::pin(async move {
                if !looking.swap(true, Ordering::SeqCst) {
                    let _go = release.acquire().await.unwrap();
                }
            })
        }
    });
    let s = server_with(&fake, Some((hold, looked))).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let sam = |pin: Option<&str>| StartRequest {
        again: pin.is_some(),
        people: vec![PersonRequest {
            plex_user: "3".into(),
            becomes: Becomes::Profile,
            profile: None,
            pin: pin.map(str::to_owned),
        }],
        ..StartRequest::default()
    };
    let id = s.moving_in.start(s.account, s.profile, sam(None)).await.unwrap();
    for _ in 0..400 {
        if looking.load(Ordering::SeqCst) {
            break;
        }
        s.clock.advance(Duration::from_secs(1));
        s.jobs.wake();
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(looking.load(Ordering::SeqCst), "never looked");

    // Stopped and picked up while its job is held mid-step.
    s.moving_in.stop_run(id).await.unwrap();
    let stopped = s.moving_in.state().await.unwrap();
    assert_eq!(stopped.state, MoveStateName::Stopped);
    s.signed_in(&fake).await;
    // The picked-up run's job waits until the stopped one has ended, so
    // the stopped one writes last whatever it writes.
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    assert_eq!(s.moving_in.start(s.account, s.profile, sam(Some(SAM_PIN))).await.unwrap(), id, "picked up");
    let picked_up = s.moving_in.state().await.unwrap().run.unwrap();
    assert_eq!(picked_up.step, "reading");
    // The stopped job ends its step now: what it saved would undo the
    // pick-up, back at finding with Sam still needing a PIN.
    release.add_permits(1);
    s.job_ended(id).await;
    s.jobs.resume(moving_in::MOVE).await.unwrap();
    let done = s.until(MoveStateName::Finished).await.run.unwrap();
    let sam_now = done.progress.people.iter().find(|p| p.plex_user == "3").unwrap();
    assert!(sam_now.why.is_none(), "{sam_now:?}");
    assert_eq!(sam_now.pin, Some(moving_in::PinOutcome::Kept));
    let (sam_profile, _) = s.profile_named("Sam").await.unwrap();
    assert_eq!(s.watched(sam_profile, s.arrival).await, Some((true, 2)), "their history came");
}

/// A move stopped while its job waits for Plex, and picked up before the
/// answer comes: the stopped job writes nothing of what it read (titles, a
/// collection, what was brought) and tells of no step, though the run is
/// running again. The picked-up move then brings it all, once.
async fn a_stopped_job_brings_and_tells_nothing_once_picked_up(path: &str, step: &str) {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.channel().await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.hold_path(Some(path));
    let id = s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.asked_held(&fake).await;
    assert_eq!(s.moving_in.state().await.unwrap().run.unwrap().step, step);

    s.moving_in.stop_run(id).await.unwrap();
    s.signed_in(&fake).await;
    // The picked-up run's job waits until the stopped one has ended.
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    let again = StartRequest { again: true, ..StartRequest::default() };
    assert_eq!(s.moving_in.start(s.account, s.profile, again).await.unwrap(), id, "picked up");
    let mut told = s.moving_in.changes();
    let run: &'static str = "SELECT step || progress || choices FROM moving_in_runs";
    let kept = async || {
        let mut counts = Vec::new();
        for sql in [
            "SELECT COUNT(*) FROM moving_in_titles",
            "SELECT COUNT(*) FROM moving_in_brought",
            "SELECT COUNT(*) FROM collections",
            "SELECT COUNT(*) FROM libraries",
        ] {
            counts.push(s.count(sql).await);
        }
        let run: String = sqlx::query_scalar(run).fetch_one(s.db.read()).await.unwrap();
        (counts, run)
    };
    let before = kept().await;

    fake.hold_path(None);
    s.job_ended(id).await;
    assert_eq!(kept().await, before, "the stopped job wrote after the run was picked up");
    assert!(told.try_recv().is_err(), "the stopped job told of the run after it was picked up");

    s.jobs.resume(moving_in::MOVE).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let films = s.library_named("Films").await;
    let mut names: Vec<String> = s.collections(films).await.into_iter().map(|c| c.title).collect();
    let all = names.len();
    names.sort();
    names.dedup();
    assert!(all > 0 && names.len() == all, "each collection once: {names:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_stopped_reading_titles_adds_none_once_picked_up() {
    a_stopped_job_brings_and_tells_nothing_once_picked_up("library/sections/1/all", "reading").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_job_stopped_bringing_collections_makes_none_once_picked_up() {
    a_stopped_job_brings_and_tells_nothing_once_picked_up("library/sections/1/collections", "collections").await;
}

/// The owner's own Plex profile with a PIN (moving-in.md#people-and-limits):
/// the plan says so, so one is offered for their profile here, and their
/// history is read with their own sign-in, never asking Plex for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_owner_whose_plex_profile_has_a_pin_moves_in_without_it() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.protect_owner();
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let plan = s.plan().await;
    let you = plan.people.iter().find(|p| p.kind == moving_in::PersonKind::You).unwrap();
    assert!(you.protected, "a PIN is offered for their profile");
    assert!(you.counts.is_some(), "what they watched is counted");
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        pin: Some("4321".into()),
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    let done = s.until(MoveStateName::Finished).await.run.unwrap();
    let alex = done.progress.people.iter().find(|p| p.name == "Alex").unwrap();
    assert!(alex.why.is_none() && alex.pin.is_none(), "{alex:?}");
    assert_eq!(s.watched(s.profile, s.arrival).await, Some((true, 1)));
    assert!(s.has_pin(s.profile).await, "the PIN typed for them");
    assert!(!fake.requests().iter().any(|r| r.contains("uuid-alex/switch")), "never switched to");
}

/// A new sign-in started while a poll checks the one before drops that
/// one, under the session's lock (moving-in.md#signing-in); two polls of
/// one PIN take it once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_started_while_one_is_checked_drops_the_one_checked() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.clock.advance(Duration::from_secs(1));
    let waiting_for = async |n: u32| {
        for _ in 0..200 {
            if fake.path_waiting() >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no PIN check came");
    };
    let first = s.moving_in.start_sign_in().await.unwrap();
    fake.allow();
    fake.hold_path(Some("api/v2/pins/1"));
    let poll = tokio::spawn({
        let mi = s.moving_in.clone();
        async move { mi.sign_in_state().await }
    });
    waiting_for(1).await;
    let second = s.moving_in.start_sign_in().await.unwrap();
    assert_ne!(first.code, second.code);
    fake.hold_path(None);
    let dropped = poll.await.unwrap().unwrap();
    assert!(!dropped.signed_in && dropped.waiting, "the PIN checked was replaced meanwhile: {dropped:?}");
    assert!(!s.moving_in.sign_in_state().await.unwrap().waiting, "the new one, allowed, signs in");

    s.moving_in.start_sign_in().await.unwrap();
    fake.hold_path(Some("api/v2/pins/3"));
    let polls: Vec<_> = (0..2)
        .map(|_| {
            let mi = s.moving_in.clone();
            tokio::spawn(async move { mi.sign_in_state().await })
        })
        .collect();
    waiting_for(2).await;
    fake.hold_path(None);
    for poll in polls {
        let state = poll.await.unwrap().unwrap();
        assert!(state.signed_in && !state.waiting, "{state:?}");
    }
}

/// Profile pictures Plex won't give (moving-in.md#people-and-limits): a
/// 5xx or a 404 is said as unread, one too large or at an address the
/// server may not ask as unsupported; none is marked brought until kept,
/// a picked-up move looks again for those unread, and moving in again
/// for the rest.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn profile_pictures_plex_wont_give_are_said_and_looked_for_again() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.add_picture("/users/uuid-alex/avatar", vec![0; 2 * 1024 * 1024]);
    fake.answer_avatar("uuid-robin", FakeAvatar::Status(500));
    fake.answer_avatar("uuid-sam", FakeAvatar::Status(404));
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let sam = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::Profile, profile: None, pin: None }],
        ..StartRequest::default()
    };
    let id = s.moving_in.start(s.account, s.profile, sam).await.unwrap();
    let done = s.until(MoveStateName::Finished).await.run.unwrap();
    let not_kept = |progress: &moving_in::Progress, name: &str| {
        progress.people.iter().find(|p| p.name == name).unwrap().not_kept.clone()
    };
    assert!(not_kept(&done.progress, "Alex").contains(&"picture_unsupported".to_owned()), "too large");
    assert!(not_kept(&done.progress, "Robin").contains(&"picture_unread".to_owned()), "a 5xx");
    assert!(not_kept(&done.progress, "Sam").contains(&"picture_unread".to_owned()), "a 404");
    assert_eq!(s.count("SELECT COUNT(*) FROM profile_pictures").await, 0);
    assert_eq!(s.count("SELECT COUNT(*) FROM moving_in_brought WHERE kind = 'profile_picture'").await, 0);

    // Picked up at its report with no sign-in: it doesn't wait for one
    // just to look again, and what's unread stays said.
    let stop_at = async |step: &str| {
        let mut tx = s.db.write().await.unwrap();
        sqlx::query(
            "UPDATE moving_in_runs SET state = 'stopped', step = ?2, why = 'asked', report = NULL WHERE id = ?1",
        )
        .bind(id)
        .bind(step)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    };
    stop_at("report").await;
    s.moving_in.forget();
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    let unsigned = s.until(MoveStateName::Finished).await.run.unwrap();
    assert_eq!(unsigned.id, id);
    assert!(not_kept(&unsigned.progress, "Robin").contains(&"picture_unread".to_owned()), "still unread");

    // Picked up as if stopped at its markers, Robin's picture given now.
    stop_at("markers").await;
    fake.give_avatar("uuid-robin");
    fake.add_picture("/users/uuid-robin/avatar", profile_picture(20));
    s.signed_in(&fake).await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    let picked_up = s.until(MoveStateName::Finished).await.run.unwrap();
    assert_eq!(picked_up.id, id);
    assert!(!not_kept(&picked_up.progress, "Robin").iter().any(|n| n.starts_with("picture")), "kept now");
    assert!(not_kept(&picked_up.progress, "Sam").contains(&"picture_unread".to_owned()), "still a 404");
    let (robin, _) = s.profile_named("Robin").await.unwrap();
    let kept: Option<Uuid> = sqlx::query_scalar("SELECT target FROM moving_in_brought WHERE kind = 'profile_picture'")
        .fetch_optional(s.db.read())
        .await
        .unwrap();
    assert_eq!(kept, Some(robin), "marked brought once kept");

    // Moving in again: Sam's picture at an address the server may not ask.
    fake.answer_avatar("uuid-sam", FakeAvatar::At("http://example.invalid/sam.png".into()));
    s.signed_in(&fake).await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    let caught_up = s.until(MoveStateName::Finished).await.run.unwrap();
    assert_eq!(caught_up.kind, "catch_up");
    assert!(not_kept(&caught_up.progress, "Sam").contains(&"picture_unsupported".to_owned()));
    assert!(!not_kept(&caught_up.progress, "Robin").iter().any(|n| n.starts_with("picture")), "not asked again");
}

/// Plays deleted on Plex while its history is read shift none past
/// (moving-in.md#watch-state-and-history): pages go by when the plays
/// were watched, not by how many came before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plays_deleted_on_plex_as_its_history_is_read_shift_none_past() {
    let fake = FakePlex::start().await;
    plex(&fake);
    // More than two pages of Alex's plays, two to a second.
    for i in 0..2_500_i64 {
        fake.add_play(FakePlay {
            id: 10_000 + i,
            account: 1,
            rating_key: "101".into(),
            section: "1".into(),
            viewed_at: 1_790_000_000 + i / 2,
            device: 1,
        });
    }
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        libraries: vec![LibraryRequest { section: "2".into(), bring: false, into: None, new: false, name: None }],
        ..StartRequest::default()
    };
    // The 100 newest, read on the first page, deleted just after it.
    fake.forget_plays_after_a_page(100);
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    let done = s.until(MoveStateName::Finished).await.run.unwrap();
    let alex = done.progress.people.iter().find(|p| p.name == "Alex").unwrap();
    assert_eq!(alex.plays, 2_500, "{alex:?}");
    assert_eq!(s.count("SELECT COUNT(*) FROM history").await, 2_500);
    assert!(fake.requests().iter().any(|r| r.contains("viewedAt%3C=")), "paged by when they were watched");
}

#[tokio::test]
async fn a_plex_whose_history_ignores_when_is_read_by_place() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.ignore_viewed_before();
    for i in 0..2_500_i64 {
        fake.add_play(FakePlay {
            id: 10_000 + i,
            account: 1,
            rating_key: "101".into(),
            section: "1".into(),
            viewed_at: 1_790_000_000 + i,
            device: 1,
        });
    }
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        libraries: vec![LibraryRequest { section: "2".into(), bring: false, into: None, new: false, name: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    let done = s.until(MoveStateName::Finished).await.run.unwrap();
    let alex = done.progress.people.iter().find(|p| p.name == "Alex").unwrap();
    assert_eq!(alex.plays, 2_500, "{alex:?}");
    let history = fake.requests().iter().filter(|r| r.contains("/status/sessions/history/all")).count();
    assert!(history <= 5, "read {history} pages");
}

/// Moving in again makes smart, in place, a collection an earlier move
/// brought as Plex listed it, once its filter translates and while it's
/// unchanged here (moving-in.md#smart-collections-and-playlists); one
/// changed here since stays as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_in_again_makes_an_unchanged_listed_collection_smart_in_place() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let request = StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        ..StartRequest::default()
    };
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    let first = s.until(MoveStateName::Finished).await.run.unwrap().id;
    let films = s.library_named("Films").await;
    let science = s.collections(films).await.into_iter().find(|c| c.title == "Science fiction").unwrap();
    let listed = s.collections(films).await.into_iter().find(|c| c.title == "The T films").unwrap();

    // As an earlier move that couldn't translate Science fiction's filter
    // left it: ordinary, holding what Plex listed, recorded as brought so
    // by a move from before moves kept when they last changed it; and on
    // Home, pinned.
    let change = catalog::CollectionChange {
        rule: Some(None),
        by: Some((s.profile, catalog::Access::everything())),
        ..Default::default()
    };
    s.catalog.change_collection(science.id, change).await.unwrap();
    s.catalog.set_rows(catalog::RowPlace::Home, &[science.id]).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE moving_in_brought SET value = json_remove(json_set(value, '$.outcome.how', 'as_listed'), '$.unedited')
         WHERE kind = 'collection' AND plex_key = '502'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    // Made during the first move, which ended after.
    sqlx::query("UPDATE collections SET created = ?2, updated = ?2 WHERE id = ?1")
        .bind(science.id)
        .bind(1_795_000_000_000_i64)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE moving_in_runs SET started = ?2 - 1, ended = ?2 + 1 WHERE id = ?1")
        .bind(first)
        .bind(1_795_000_000_000_i64)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // The T films' record says when the move last changed it.
    let unedited: Option<i64> = sqlx::query_scalar(
        "SELECT json_extract(value, '$.unedited') FROM moving_in_brought WHERE kind = 'collection' AND plex_key = '503'",
    )
    .fetch_one(s.db.read())
    .await
    .unwrap();
    assert_eq!(unedited, Some(listed.updated));

    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let now = s.catalog.collection(science.id).await.unwrap().expect("the same collection");
    assert_eq!(now.kind, catalog::CollectionKind::Smart, "made smart in place");
    assert!(format!("{:?}", now.rule).contains("Science Fiction"));
    assert_eq!(s.collections(films).await.len(), 3, "nothing added twice");
    let home = s.catalog.row_collections(catalog::RowPlace::Home).await.unwrap();
    assert_eq!(home.iter().map(|c| c.id).collect::<Vec<_>>(), [science.id], "its pin kept");
    let report = s.moving_in.report().await.unwrap().unwrap();
    let brought = report["care"]["collections"].as_array().unwrap();
    let outcome = |key: &str| brought.iter().find(|c| c["plex_key"] == key).unwrap().clone();
    assert_eq!((outcome("502")["how"].as_str(), outcome("502")["made_smart"].as_bool()), (Some("smart"), Some(true)));
    // Its filter still doesn't translate: found again, and still unchanged.
    assert_eq!(outcome("503")["how"], "found_again");

    // Changed here since the move: it stays ordinary.
    let change = catalog::CollectionChange {
        rule: Some(None),
        by: Some((s.profile, catalog::Access::everything())),
        ..Default::default()
    };
    s.catalog.change_collection(science.id, change).await.unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "UPDATE moving_in_brought SET value = json_set(value, '$.outcome.how', 'as_listed', '$.unedited', 1)
         WHERE kind = 'collection' AND plex_key = '502'",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..StartRequest::default() }).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let now = s.catalog.collection(science.id).await.unwrap().unwrap();
    assert_eq!(now.kind, catalog::CollectionKind::Manual, "changed here since: left as it is");
    let report = s.moving_in.report().await.unwrap().unwrap();
    let science_brought =
        report["care"]["collections"].as_array().unwrap().iter().find(|c| c["plex_key"] == "502").unwrap().clone();
    assert_eq!(science_brought["how"], "found_again");
}

/// A move whose job gave up, but whose stop couldn't be saved then, stops
/// as the move is next read, rather than stay running with no job.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_that_gave_up_unsaved_stops_when_next_read() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    let id = s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;

    // The stop can't be saved as the job gives up.
    s.execute(
        "CREATE TRIGGER refuse_stop BEFORE UPDATE ON moving_in_runs WHEN NEW.state = 'stopped'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    let gave_up = s.moving_in.handler().gave_up(&id.to_string(), "failed for good").await;
    assert!(gave_up.is_err(), "the queue tries it again");
    assert_eq!(s.moving_in.state().await.unwrap().state, MoveStateName::WaitingForPlex);

    // Saved once it can be, as the move is read.
    s.execute("DROP TRIGGER refuse_stop").await;
    let state = s.moving_in.state().await.unwrap();
    assert_eq!(state.state, MoveStateName::Stopped);
    assert_eq!(state.run.unwrap().why.as_deref(), Some("failed"));
    assert!(!state.signed_in, "a failed move forgets the sign-in");
}

/// A failed move whose own stop wasn't saved, stopped by Stop, says it
/// failed; picked up by Move in again, it goes on, not stopped again as
/// failed as the move is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_move_stopped_and_picked_up_goes_on() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    let id = s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;

    // Only a failed stop can't be saved.
    s.execute(
        "CREATE TRIGGER refuse_failed BEFORE UPDATE ON moving_in_runs WHEN NEW.why = 'failed'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    assert!(s.moving_in.handler().gave_up(&id.to_string(), "failed for good").await.is_err());
    s.execute("DROP TRIGGER refuse_failed").await;
    s.moving_in.stop().await.unwrap();
    assert_eq!(s.moving_in.state().await.unwrap().run.unwrap().why.as_deref(), Some("failed"), "it failed");

    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..without_sam() }).await.unwrap();
    let state = s.moving_in.state().await.unwrap();
    assert_ne!(state.state, MoveStateName::Stopped, "{state:?}");
    assert!(state.run.unwrap().why.is_none());
}

/// A move whose job can't be queued stops as failed, keeping the sign-in
/// to start again with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_whose_job_cant_be_queued_stops_signed_in() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let mut s = server(&fake).await;
    s.moving_in = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER refuse_move BEFORE INSERT ON jobs WHEN NEW.kind = 'moving_in.plex'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    assert!(s.moving_in.start(s.account, s.profile, without_sam()).await.is_err());
    let state = s.moving_in.state().await.unwrap();
    assert_eq!(state.state, MoveStateName::Stopped);
    assert_eq!(state.run.unwrap().why.as_deref(), Some("failed"));
    assert!(state.signed_in, "the sign-in is kept");
}

/// At start, a move left running with no job to go on with it stops, as
/// failed; one with its job stays running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_left_running_with_no_job_stops_at_start() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;

    s.moving_in.recover().await.unwrap();
    assert_eq!(s.moving_in.state().await.unwrap().state, MoveStateName::WaitingForPlex, "its job is queued");

    // Its job goes, the run left running.
    for job in s.jobs.list(50).await.unwrap().into_iter().filter(|j| j.kind == moving_in::MOVE) {
        s.jobs.cancel(job.id).await.unwrap();
    }
    s.moving_in.recover().await.unwrap();
    let state = s.moving_in.state().await.unwrap();
    assert_eq!(state.state, MoveStateName::Stopped);
    assert_eq!(state.run.unwrap().why.as_deref(), Some("failed"));
}

/// At start, a move left running with no job stops even when what finished
/// moves read can't be cleared.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_left_running_stops_at_start_when_clearing_fails() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;
    for job in s.jobs.list(50).await.unwrap().into_iter().filter(|j| j.kind == moving_in::MOVE) {
        s.jobs.cancel(job.id).await.unwrap();
    }

    // Clearing fails: the table it clears isn't there.
    s.execute("ALTER TABLE moving_in_states RENAME TO moving_in_states_away").await;
    let recovered = s.moving_in.recover().await;
    s.execute("ALTER TABLE moving_in_states_away RENAME TO moving_in_states").await;
    recovered.unwrap();
    let state = s.moving_in.state().await.unwrap();
    assert_eq!(state.state, MoveStateName::Stopped);
    assert_eq!(state.run.unwrap().why.as_deref(), Some("failed"));
}

/// A move whose job can't be queued, nor its stop saved then, stops as the
/// move is next read, still keeping the sign-in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_never_queued_keeps_the_sign_in_when_stopped_later() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER refuse_move BEFORE INSERT ON jobs WHEN NEW.kind = 'moving_in.plex'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    s.execute(
        "CREATE TRIGGER refuse_stop BEFORE UPDATE ON moving_in_runs WHEN NEW.state = 'stopped'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    assert!(s.moving_in.start(s.account, s.profile, without_sam()).await.is_err());

    s.execute("DROP TRIGGER refuse_stop").await;
    let state = s.moving_in.state().await.unwrap();
    assert_eq!(state.state, MoveStateName::Stopped);
    assert_eq!(state.run.unwrap().why.as_deref(), Some("failed"));
    assert!(state.signed_in, "the sign-in is kept");
}

/// A job that fails for good after its run was stopped and picked up again
/// leaves the picked-up run going: its job, queued again, goes on with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_give_up_after_the_move_was_picked_up_leaves_it_going() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    let id = s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;
    // Its job doesn't run again here: the test plays its part.
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    for _ in 0..200 {
        if !s.jobs.list(50).await.unwrap().iter().any(|j| j.kind == moving_in::MOVE && j.running) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    s.moving_in.stop().await.unwrap();
    s.moving_in.start(s.account, s.profile, StartRequest { again: true, ..without_sam() }).await.unwrap();

    // As if the job stopped with the run were still ending, picking up
    // having queued it again meanwhile.
    s.execute("UPDATE jobs SET running = 1, again = 1 WHERE kind = 'moving_in.plex'").await;
    s.moving_in.handler().gave_up(&id.to_string(), "failed for good").await.unwrap();
    let state = s.moving_in.state().await.unwrap();
    assert_ne!(state.state, MoveStateName::Stopped, "{state:?}");
    assert!(state.run.unwrap().why.is_none());
}

/// A move whose job gives up keeps a sign-in made since its job ran
/// (after a restart, say).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_give_up_keeps_a_sign_in_made_since_its_job_ran() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    let id = s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;

    // Signed in again since its job ran: kept. Its job is paused, so it
    // doesn't run again with the new sign-in first.
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    s.moving_in.forget();
    s.clock.advance(Duration::from_secs(1));
    s.moving_in.start_sign_in().await.unwrap();
    fake.allow();
    assert!(s.moving_in.sign_in_state().await.unwrap().signed_in);
    s.moving_in.handler().gave_up(&id.to_string(), "failed for good").await.unwrap();
    let state = s.moving_in.state().await.unwrap();
    assert_eq!(state.state, MoveStateName::Stopped);
    assert_eq!(state.run.unwrap().why.as_deref(), Some("failed"));
    assert!(state.signed_in, "a sign-in made since is kept");
}

/// A move whose job gives up with the sign-in it ran with forgets it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_give_up_forgets_the_sign_in_its_job_ran_with() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    let id = s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;
    s.moving_in.handler().gave_up(&id.to_string(), "failed for good").await.unwrap();
    let state = s.moving_in.state().await.unwrap();
    assert_eq!(state.state, MoveStateName::Stopped);
    assert!(!state.signed_in, "the sign-in it ran with is forgotten");
}

/// The move, Sam (who has a PIN) left out.
pub(crate) fn without_sam() -> StartRequest {
    StartRequest {
        people: vec![PersonRequest { plex_user: "3".into(), becomes: Becomes::LeaveOut, profile: None, pin: None }],
        ..StartRequest::default()
    }
}

impl Server {
    /// Runs `sql` in a write of its own.
    async fn execute(&self, sql: &'static str) {
        self.execute_made(sql.to_owned()).await;
    }

    /// [`Self::execute`], for SQL a test puts together.
    async fn execute_made(&self, sql: String) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sqlx::AssertSqlSafe(sql)).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// When `work` came to the library named `library`, and when it first
    /// had a copy here, in seconds.
    async fn added(&self, library: &str, work: Uuid) -> (i64, i64) {
        let library = self.library_named(library).await;
        let row = sqlx::query(
            "SELECT lw.added / 1000, w.added / 1000 FROM library_works lw JOIN works w ON w.id = lw.work_id
             WHERE lw.library_id = ?1 AND lw.work_id = ?2",
        )
        .bind(library)
        .bind(work)
        .fetch_one(self.db.read())
        .await
        .unwrap();
        (row.get(0), row.get(1))
    }

    /// The only work of `kind`.
    async fn only(&self, kind: &str) -> Uuid {
        let works: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM works WHERE kind = ?1")
            .bind(kind)
            .fetch_all(self.db.read())
            .await
            .unwrap();
        assert_eq!(works.len(), 1, "{kind}: {works:?}");
        works[0]
    }

    /// Scans each of the library's locations.
    async fn scan(&self, library: &str) {
        let library = self.library_named(library).await;
        let locations: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM locations WHERE library_id = ?1")
            .bind(library)
            .fetch_all(self.db.read())
            .await
            .unwrap();
        let scanner = scan::Scanner::new(self.context.clone(), self.catalog.clone(), self.connections.clone());
        for location in locations {
            scanner.scan(location, || false).await.unwrap();
        }
    }
}

/// Plex's dates added (moving-in.md#the-librarys-care): a work's moves
/// earlier, to when Plex had it, and its season's and show's with it; one
/// later than this server's is left, and neither moving in again nor a scan
/// moves a date later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dates_added_only_move_earlier() {
    const HERE: i64 = 1_795_000_000;
    const DAY: i64 = 86_400;
    let fake = FakePlex::start().await;
    plex(&fake);
    // Plex had Arrival a day after this server did; the episode long before.
    fake.set_extra("101", serde_json::json!({ "addedAt": HERE + DAY }));
    fake.set_extra("202", serde_json::json!({ "addedAt": HERE - 300 * DAY }));
    let s = server(&fake).await;
    s.clock.advance(Duration::from_secs(2 * DAY as u64));
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;

    assert_eq!(s.added("Films", s.arrival).await, (HERE, HERE), "Plex's later date is left");
    let (episode, season, show) = (s.only("episode").await, s.only("season").await, s.only("show").await);
    for work in [episode, season, show] {
        assert_eq!(s.added("TV", work).await, (HERE - 300 * DAY, HERE - 300 * DAY), "{work}");
    }
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["dates_added"], 1, "{}", report["care"]);

    // On Plex since: Arrival's date earlier, the episode's later.
    fake.set_extra("101", serde_json::json!({ "addedAt": HERE - 10 * DAY }));
    fake.set_extra("202", serde_json::json!({ "addedAt": HERE - 100 * DAY }));
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.added("Films", s.arrival).await, (HERE - 10 * DAY, HERE - 10 * DAY));
    assert_eq!(s.added("TV", show).await.0, HERE - 300 * DAY, "never later");
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["dates_added"], 1, "{}", report["care"]);

    // A scan of files changed since keeps them.
    std::fs::write(s.media.path().join("Films/Arrival (2016)/Arrival (2016).mkv"), b"arrival, again").unwrap();
    std::fs::write(s.media.path().join("TV/Severance/Season 01/Severance - S01E01.mkv"), b"sev, again").unwrap();
    s.scan("Films").await;
    s.scan("TV").await;
    assert_eq!(s.added("Films", s.arrival).await, (HERE - 10 * DAY, HERE - 10 * DAY));
    for work in [episode, season, show] {
        assert_eq!(s.added("TV", work).await, (HERE - 300 * DAY, HERE - 300 * DAY), "{work}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_counts_the_dates_and_markers_already_written() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.set_extra(
        "101",
        serde_json::json!({
            "addedAt": 1_700_000_000,
            "Marker": [{ "type": "intro", "startTimeOffset": 0, "endTimeOffset": 30000 }]
        }),
    );
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    // Both writes commit, but saving the section's totals fails.
    s.execute(
        "CREATE TRIGGER refuse_totals BEFORE UPDATE OF progress ON moving_in_runs
         WHEN NEW.step = 'markers' AND EXISTS (SELECT 1 FROM moving_in_titles WHERE markers_written)
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    let mut changed = s.moving_in.works_written();
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.refused().await;
    assert_eq!(changed.try_recv().unwrap(), s.arrival);
    assert_eq!(s.count("SELECT COUNT(*) FROM markers WHERE source = 'plex'").await, 1);

    fake.set_extra("101", serde_json::json!({}));
    s.execute("DROP TRIGGER refuse_totals").await;
    s.until(MoveStateName::Finished).await;
    assert!(changed.try_recv().is_err(), "no change on replay");
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["dates_added"], 1);
    assert_eq!(report["care"]["markers"]["copies"], 1);
    let films = report["libraries"].as_array().unwrap().iter().find(|l| l["section"] == "1").unwrap();
    assert_eq!(films["markers"], 1);
}

/// A poster Plex can't give while it answers everything else is left
/// behind and counted, and the move goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_damaged_poster_is_counted_and_the_move_goes_on() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.break_item("poster");
    fake.set_extra(
        "101",
        serde_json::json!({ "Field": [{"name": "thumb", "locked": true}], "thumb": "/library/metadata/poster" }),
    );
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["artwork"]["unreadable"], 1, "{}", report["care"]);
    assert_eq!(report["care"]["artwork"]["pictures"], 0);
}

/// A picture is written with its record, so a move halted there brings it
/// on the retry rather than take it for one chosen here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_picture_whose_record_fails_is_brought_on_the_retry() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let path = "/library/metadata/101/thumb/9";
    fake.add_picture(path, picture());
    fake.set_extra("101", serde_json::json!({"Field": [{"name": "thumb", "locked": true}], "thumb": path}));
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER refuse_picture BEFORE INSERT ON moving_in_brought WHEN NEW.kind = 'picture'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.refused().await;
    assert!(s.catalog.owner_picture(s.arrival, "poster").await.unwrap().flatten().is_none(), "not without its record");
    s.execute("DROP TRIGGER refuse_picture").await;
    s.until(MoveStateName::Finished).await;
    assert!(s.catalog.owner_picture(s.arrival, "poster").await.unwrap().flatten().is_some());
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["artwork"]["pictures"], 1);
    assert_eq!(report["care"]["artwork"]["kept_here"], 0);
}

/// So is a field, a rating with the country it was given in: one here with
/// no record would read as edited here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_field_whose_record_fails_is_brought_on_the_retry() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let lock = serde_json::json!({ "name": "contentRating", "locked": true });
    fake.set_extra("101", serde_json::json!({ "Field": [lock], "contentRating": "gb/15" }));
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER refuse_edit BEFORE INSERT ON moving_in_brought WHEN NEW.kind = 'edit'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.refused().await;
    assert_ne!(s.field(s.arrival, "content_rating").await.1, "owner", "not without its record");
    s.execute("DROP TRIGGER refuse_edit").await;
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.rating(s.arrival).await, (Some("15".to_owned()), Some(15)));
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["edits"]["fields"], 1);
    assert_eq!(report["care"]["edits"]["kept_here"], 0);
}

/// What a person watched is brought with its record too, so a move halted
/// there doesn't bring it again over what changed here since.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_watch_state_whose_record_fails_is_brought_on_the_retry() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let kept = "SELECT (SELECT COUNT(*) FROM work_states) + (SELECT COUNT(*) FROM progress)";
    assert_eq!(s.count(kept).await, 0);
    s.execute(
        "CREATE TRIGGER refuse_state BEFORE UPDATE OF brought ON moving_in_states
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.refused().await;
    assert_eq!(s.count(kept).await, 0, "not without its record");
    s.execute("DROP TRIGGER refuse_state").await;
    s.until(MoveStateName::Finished).await;
    assert!(s.count(kept).await > 0);
}

/// So is a recording rule: one here with no record would read as one the
/// profile had already, and the report say it wasn't made.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rule_whose_record_fails_is_made_on_the_retry() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.channel().await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER refuse_rule BEFORE INSERT ON moving_in_brought WHEN NEW.kind = 'rule'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.refused().await;
    assert_eq!(s.count("SELECT COUNT(*) FROM live_rules").await, 0, "not without its record");
    s.execute("DROP TRIGGER refuse_rule").await;
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.count("SELECT COUNT(*) FROM live_rules").await, 1);
    let report = s.moving_in.report().await.unwrap().unwrap();
    let rules = report["care"]["recording_rules"].as_array().unwrap();
    let rule = rules.iter().find(|r| r["plex_key"] == "701").unwrap();
    assert_eq!((&rule["made"], &rule["why"]), (&serde_json::json!(true), &serde_json::Value::Null), "{rule}");
}

/// A recording rule saved is made, though the schedule can't be worked out
/// just after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rule_made_though_the_schedule_fails_is_said_made() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    let s = server(&fake).await;
    s.channel().await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER refuse_recording BEFORE INSERT ON live_recordings
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let report = s.moving_in.report().await.unwrap().unwrap();
    let rules = report["care"]["recording_rules"].as_array().unwrap();
    let rule = rules.iter().find(|r| r["plex_key"] == "701").unwrap();
    assert_eq!((&rule["made"], &rule["why"]), (&serde_json::json!(true), &serde_json::Value::Null), "{rule}");
}

/// A field that already has Plex's value is kept as brought with that
/// value, over an older one, so Plex's next change still comes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_field_found_with_plexs_value_still_follows_plex() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let rated = |rating: &str| serde_json::json!({ "Field": [{ "name": "contentRating", "locked": true }], "contentRating": rating });
    let s = server(&fake).await;
    for (plex, here_first) in [("13", None), ("15", Some("15")), ("16", None)] {
        fake.set_extra("101", rated(plex));
        if let Some(rating) = here_first {
            // As a move halted before it recorded the field leaves it.
            let edit = catalog::Edit::Set(serde_json::json!(rating));
            s.catalog.edit_work(s.arrival, &[("content_rating".to_owned(), edit)]).await.unwrap();
        }
        s.signed_in(&fake).await;
        let _ = s.plan().await;
        s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
        s.until(MoveStateName::Finished).await;
        assert_eq!(s.rating(s.arrival).await.0.as_deref(), Some(plex));
    }
}

/// Titles Plex can't give together are read one at a time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn titles_plex_wont_give_together_are_read_one_at_a_time() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.refuse_batches();
    let s = server(&fake).await;
    for n in 2..=4 {
        fake.add_title(FakeTitle {
            title: format!("Edited {n}"),
            extra: serde_json::json!({ "Field": [{ "name": "title", "locked": true }] }),
            ..episode(&s, n, &format!("{}", 300 + n))
        });
    }
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.count("SELECT COUNT(*) FROM works WHERE kind = 'episode' AND title LIKE 'Edited %'").await, 3);
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert!(report["care"]["problems"].is_null(), "{}", report["care"]);
}

/// A collection Plex won't give whole is brought as listed, and it's said.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_collection_plex_wont_give_whole_is_said() {
    let fake = FakePlex::start().await;
    plex(&fake);
    care(&fake);
    fake.break_item("501");
    fake.break_item("poster");
    fake.add_collection(FakeCollection {
        section: "1".into(),
        rating_key: "504".into(),
        title: "Damaged poster".into(),
        items: vec!["101".into()],
        extra: serde_json::json!({
            "thumb": "/library/metadata/poster", "Field": [{ "name": "thumb", "locked": true }],
        }),
        ..FakeCollection::default()
    });
    let s = server(&fake).await;
    s.channel().await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let collections = s.collections(s.library_named("Films").await).await;
    assert!(collections.iter().any(|c| c.title == "Favorites"));
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["problems"], serde_json::json!(["collections_unread"]));
    assert_eq!(report["care"]["artwork"]["unreadable"], 1, "the other's poster: {}", report["care"]["artwork"]);
}

/// A title with more labels on Plex than fit keeps the one that hides it
/// from someone brought.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_label_that_hides_a_title_comes_before_the_rest() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let mut labels: Vec<_> = (100..160).map(|id| serde_json::json!({ "id": id, "tag": format!("L{id}") })).collect();
    // Hidden only from someone left out, and first on Plex's list.
    labels.push(serde_json::json!({ "id": 0, "tag": "Gore" }));
    labels.push(serde_json::json!({ "id": 999, "tag": "Horror" }));
    fake.set_filters("3", "label!=Gore", "");
    fake.set_extra("101", serde_json::json!({ "Label": labels }));
    let s = server(&fake).await;
    // Room for one more.
    let own: Vec<String> = (1..catalog::LABELS_AT_MOST).map(|n| format!("Own {n}")).collect();
    s.catalog.set_work_labels(s.arrival, &own).await.unwrap();
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let kept = s.catalog.work_labels(s.arrival).await.unwrap();
    assert_eq!(kept.len(), catalog::LABELS_AT_MOST);
    assert!(kept.iter().any(|l| l == "Horror"), "{kept:?}");
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["edits"]["not_kept"]["labels"], 1, "{}", report["care"]["edits"]);
    assert_eq!(report["care"]["edits"]["labeled"], 1);
}

/// What Plex's limits lose is said only of a profile the move makes: one
/// left out or found again takes none of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn limits_are_said_only_of_a_profile_the_move_makes() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    let mut said = Vec::new();
    for becomes in [Becomes::LeaveOut, Becomes::Profile, Becomes::Profile] {
        s.signed_in(&fake).await;
        let _ = s.plan().await;
        let mut request = without_sam();
        request.people.push(PersonRequest { plex_user: "2".into(), becomes, profile: None, pin: None });
        s.moving_in.start(s.account, s.profile, request).await.unwrap();
        let run = s.until(MoveStateName::Finished).await.run.unwrap();
        said.push(run.progress.people.into_iter().find(|p| p.name == "Robin").unwrap().not_kept);
    }
    assert!(said[0].is_empty(), "left out: {said:?}");
    assert!(said[1].iter().any(|n| n == "only_libraries_brought"), "made: {said:?}");
    assert!(said[2].is_empty(), "found again: {said:?}");
}

/// A Plex date of zero isn't one, and doesn't hide the date another of
/// Plex's items for the same title has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_date_added_of_zero_is_left() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.set_extra("101", serde_json::json!({ "addedAt": 0 }));
    fake.set_extra("202", serde_json::json!({ "addedAt": -5 }));
    fake.add_title(FakeTitle {
        extra: serde_json::json!({ "addedAt": 1_700_000_000 }),
        ..title(
            "1",
            "103",
            1,
            "Arrival",
            "tmdb://329865",
            Some(("/plex/media/Films/Arrival (2016)/Arrival (2016).mkv", 7)),
        )
    });
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.added("Films", s.arrival).await.0, 1_700_000_000);
    assert_eq!(s.moving_in.report().await.unwrap().unwrap()["care"]["dates_added"], 1);
}

/// A title in two Plex libraries that are one here is counted once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_in_two_plex_libraries_is_counted_once() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.add_section("3", "movie", "Films again", "/plex/media/Films");
    fake.add_title(title(
        "3",
        "301",
        1,
        "Arrival",
        "tmdb://329865",
        Some(("/plex/media/Films/Arrival (2016)/Arrival (2016).mkv", 7)),
    ));
    let marked = |added: i64| {
        serde_json::json!({
            "addedAt": added, "Marker": [{ "type": "intro", "startTimeOffset": 0, "endTimeOffset": 30000 }],
        })
    };
    fake.set_extra("101", marked(1_700_000_000));
    fake.set_extra("301", marked(1_600_000_000));
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    assert_eq!(s.added("Films", s.arrival).await.0, 1_600_000_000, "both libraries were read");
    let report = s.moving_in.report().await.unwrap().unwrap();
    assert_eq!(report["care"]["dates_added"], 1, "{}", report["care"]);
    assert_eq!(report["care"]["markers"]["copies"], 1, "{}", report["care"]);
}

/// A move stopped as it writes dates writes no markers after.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_stopped_as_it_writes_dates_goes_no_further() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.set_extra(
        "101",
        serde_json::json!({
            "addedAt": 1_700_000_000,
            "Marker": [{ "type": "intro", "startTimeOffset": 0, "endTimeOffset": 30000 }],
        }),
    );
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER stop_at_dates AFTER UPDATE OF date_moved ON moving_in_titles
         BEGIN UPDATE moving_in_runs SET state = 'stopped', why = 'stopped', ended = 1 WHERE id = NEW.run_id; END",
    )
    .await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Stopped).await;
    for _ in 0..200 {
        if !s.jobs.list(50).await.unwrap().iter().any(|j| j.kind == moving_in::MOVE && j.running) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(s.added("Films", s.arrival).await.0, 1_700_000_000);
    assert_eq!(s.count("SELECT COUNT(*) FROM markers WHERE source = 'plex'").await, 0);
}

/// Stop forgets the sign-in a tab gave the move even when the stop can't
/// be saved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stop_that_cant_be_saved_forgets_the_tabs_sign_in() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let mut s = server(&fake).await;
    s.moving_in = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    let running = s.until(MoveStateName::WaitingForPlex).await;
    assert!(running.signed_in);
    s.execute(
        "CREATE TRIGGER refuse_stop BEFORE UPDATE ON moving_in_runs WHEN NEW.state = 'stopped'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    assert!(s.moving_in.stop().await.is_err());
    assert!(!s.moving_in.state().await.unwrap().signed_in);
}

/// A sign-in made since a move's job ran goes back to its tab when that
/// job gives up, to start again with.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_give_up_gives_a_newer_sign_in_back_to_its_tab() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    let id = s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;
    s.moving_in.forget();
    s.until(MoveStateName::NeedsSignIn).await;
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();

    let tab = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    s.clock.advance(Duration::from_secs(1));
    tab.start_sign_in().await.unwrap();
    // Plex goes away while its window is open: the move needs it still.
    s.execute("UPDATE moving_in_runs SET progress = json_set(progress, '$.waiting', 'plex')").await;
    fake.allow();
    assert!(tab.sign_in_state().await.unwrap().signed_in);
    assert!(s.moving_in.state().await.unwrap().signed_in, "the move has it");

    s.moving_in.handler().gave_up(&id.to_string(), "failed for good").await.unwrap();
    let state = tab.state().await.unwrap();
    assert_eq!(state.state, MoveStateName::Stopped);
    assert!(state.signed_in, "the tab has it again");
    assert!(!s.moving_in.state().await.unwrap().signed_in);
}

/// Pages that only ask about the move never push out a tab signed in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tabs_that_never_signed_in_are_forgotten_first() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let mut s = server(&fake).await;
    s.moving_in = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    s.signed_in(&fake).await;
    for tab in 2..100 {
        let _ = s.moving_in.for_tab(s.account, Uuid::from_u128(tab));
    }
    let again = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    assert!(again.sign_in_state().await.unwrap().signed_in);
}

/// A move halted before it saved that a person was done makes them as it
/// was making them, limits said and all, not as someone found again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_made_as_the_move_halted_still_says_its_limits() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER refuse_person BEFORE UPDATE OF progress ON moving_in_runs
         WHEN NEW.state = 'running' AND NEW.progress LIKE '%only_libraries_brought%'
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.refused().await;
    assert_eq!(s.count("SELECT COUNT(*) FROM moving_in_people WHERE plex_user = '2'").await, 1);
    // Tightened here meanwhile: kept.
    let (robin, _) = s.profile_named("Robin").await.unwrap();
    let mut limits = s.limits.get(robin).await.unwrap().unwrap();
    limits.hidden.push("Ours".to_owned());
    s.limits.set(robin, limits).await.unwrap();
    s.execute("DROP TRIGGER refuse_person").await;
    let run = s.until(MoveStateName::Finished).await.run.unwrap();
    assert!(s.limits.get(robin).await.unwrap().unwrap().hidden.iter().any(|l| l == "Ours"));
    let robin = run.progress.people.into_iter().find(|p| p.name == "Robin").unwrap();
    assert!(robin.not_kept.iter().any(|n| n == "only_libraries_brought"), "{:?}", robin.not_kept);
    assert_eq!(s.count("SELECT COUNT(*) FROM profiles WHERE name = 'Robin'").await, 1);
}

/// A person whose earlier profile is gone is made again with their limits,
/// even when setting them fails at first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_profile_made_again_never_goes_without_its_limits() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    s.execute("DELETE FROM profiles WHERE name = 'Robin'").await;

    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.execute(
        "CREATE TRIGGER refuse_limits BEFORE INSERT ON profile_limits
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.refused().await;
    s.execute("DROP TRIGGER refuse_limits").await;
    s.until(MoveStateName::Finished).await;
    let (robin, _) = s.profile_named("Robin").await.unwrap();
    let limits = s.limits.get(robin).await.unwrap().expect("Robin's limits");
    assert!(limits.hidden.iter().any(|l| l == "Horror"), "{limits:?}");
}

/// A move keeps the sign-in one tab gave it over an older window's from
/// another, with Plex away or before the move has begun to use it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_window_never_replaces_a_sign_in_the_move_has() {
    for begun in [true, false] {
        let fake = FakePlex::start().await;
        plex(&fake);
        let s = server(&fake).await;
        s.signed_in(&fake).await;
        let _ = s.plan().await;
        fake.set_down(true);
        s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
        s.until(MoveStateName::WaitingForPlex).await;
        s.moving_in.forget();
        s.until(MoveStateName::NeedsSignIn).await;
        if !begun {
            s.jobs.pause(moving_in::MOVE, None).await.unwrap();
        }

        let (older, newer) =
            (s.moving_in.for_tab(s.account, Uuid::from_u128(1)), s.moving_in.for_tab(s.account, Uuid::from_u128(2)));
        s.clock.advance(Duration::from_secs(1));
        older.start_sign_in().await.unwrap();
        newer.start_sign_in().await.unwrap();
        fake.allow();
        s.clock.advance(Duration::from_secs(1));
        assert!(newer.sign_in_state().await.unwrap().signed_in);
        if begun {
            s.until(MoveStateName::WaitingForPlex).await;
        }
        s.clock.advance(Duration::from_secs(1));
        assert!(older.sign_in_state().await.unwrap().signed_in);
        // The older one stays in its tab as the move's is forgotten.
        s.moving_in.stop().await.unwrap();
        assert!(older.state().await.unwrap().signed_in, "never handed over ({begun})");
        assert!(!newer.state().await.unwrap().signed_in, "the move had it ({begun})");
    }
}

/// A profile an earlier move made still hides what it hides when its
/// person is left out of this one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_label_hiding_a_title_from_an_earlier_profile_comes_first_too() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::Finished).await;

    let own: Vec<String> = (1..catalog::LABELS_AT_MOST).map(|n| format!("Own {n}")).collect();
    s.catalog.set_work_labels(s.arrival, &own).await.unwrap();
    fake.set_extra("101", serde_json::json!({ "Label": [{ "id": 1, "tag": "First" }, { "id": 2, "tag": "Horror" }] }));
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    let mut request = without_sam();
    request.people.push(PersonRequest { plex_user: "2".into(), becomes: Becomes::LeaveOut, profile: None, pin: None });
    s.moving_in.start(s.account, s.profile, request).await.unwrap();
    s.until(MoveStateName::Finished).await;
    let kept = s.catalog.work_labels(s.arrival).await.unwrap();
    assert!(kept.iter().any(|l| l == "Horror") && !kept.iter().any(|l| l == "First"), "{kept:?}");
}

/// A collection's poster Plex wouldn't give stays counted when a later
/// collection of its library makes the move wait.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_collections_lost_poster_is_counted_through_a_wait() {
    let fake = FakePlex::start().await;
    plex(&fake);
    fake.break_item("damaged");
    fake.busy_item("slow");
    for (key, title, poster) in [("501", "First", "damaged"), ("502", "Second", "slow")] {
        fake.add_collection(FakeCollection {
            section: "1".into(),
            rating_key: key.into(),
            title: title.into(),
            items: vec!["101".into()],
            extra: serde_json::json!({
                "thumb": format!("/library/metadata/{poster}"), "Field": [{ "name": "thumb", "locked": true }],
            }),
            ..FakeCollection::default()
        });
    }
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    assert_eq!(s.until(MoveStateName::WaitingForPlex).await.run.unwrap().step, "collections");
    fake.free_items();
    s.until(MoveStateName::Finished).await;
    let report = s.moving_in.report().await.unwrap().unwrap();
    // The other's poster, asked for again, isn't one either.
    assert_eq!(report["care"]["artwork"]["unreadable"], 2, "{}", report["care"]["artwork"]);
}

/// The tab that started a move has given its sign-in away: it isn't told
/// it still has it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tab_that_started_the_move_reads_as_signed_out() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let mut s = server(&fake).await;
    s.moving_in = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    assert!(s.moving_in.state().await.unwrap().signed_in, "the move is");
    assert!(!s.moving_in.sign_in_state().await.unwrap().signed_in);
}

impl Server {
    /// Waits for the move's job to fail on a write a test's trigger
    /// refused; the queue tries it again.
    async fn refused(&self) {
        let failed = "SELECT COUNT(*) FROM jobs WHERE kind = 'moving_in.plex' AND last_error LIKE '%refused%'";
        for _ in 0..400 {
            if self.count(failed).await == 1 {
                return;
            }
            self.clock.advance(Duration::from_secs(1));
            self.jobs.wake();
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("nothing was refused: {:?}", self.moving_in.state().await.unwrap());
    }
}
