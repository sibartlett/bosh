//! The Schedules Direct integration against a local stand-in for the
//! service, answering as its docs say it does.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use context::{Context, ManualClock, SeededRandom};
use integrations::{Connection, Connections, Health, Limits, OpenFailed, Registry, Role, SecretKey};
use live_api::{GuideChannelId, GuideSource, MatchedBy, ProgramKind, guide_source_of, match_channel};
use schedulesdirect::fake::FakeSchedulesDirect;
use schedulesdirect::{Lineups, LineupsError, SchedulesDirect, lineups_of};
use uuid::Uuid;

const USER: &str = "simon";
const PASSWORD: &str = "correct horse";
/// 2026-11-27T12:00:00Z.
const NOW: u64 = 1_795_780_800;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

struct Setup {
    _dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    fake: FakeSchedulesDirect,
    connections: Connections,
}

async fn setup_with(limits: Option<Limits>) -> Setup {
    let fake = FakeSchedulesDirect::start(USER, PASSWORD, NOW as i64).await;
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(NOW));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(1)));
    let mut sd = SchedulesDirect::at(context.clone(), fake.api());
    if let Some(limits) = limits {
        sd = sd.with_limits(limits);
    }
    let mut registry = Registry::new();
    registry.register(Arc::new(sd)).unwrap();
    let connections = Connections::new(context, db, registry, SecretKey::derive(&[5; 32]), dir.path().join("cache"));
    Setup { _dir: dir, clock, fake, connections }
}

async fn setup() -> Setup {
    setup_with(None).await
}

impl Setup {
    async fn add(&self, password: &str) -> Uuid {
        let sd = self.connections.registry().get("schedulesdirect").unwrap().clone();
        let settings = serde_json::json!({ "username": USER, "password": password });
        self.connections
            .store()
            .create(sd.as_ref(), "Schedules Direct", &[Role::GuideSource], settings)
            .await
            .unwrap()
            .id
    }

    async fn open(&self) -> (Uuid, Arc<dyn Connection>) {
        let id = self.add(PASSWORD).await;
        self.connections.open(id).await.unwrap();
        (id, self.connections.get(id).unwrap())
    }

    /// Moves both clocks on.
    fn advance(&self, by: Duration) {
        self.clock.advance(by);
        let now = self.clock_secs();
        self.fake.set_now(now);
    }

    fn clock_secs(&self) -> i64 {
        use context::Clock;
        self.clock.now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
    }
}

fn lineups(connection: &Arc<dyn Connection>) -> Arc<Lineups> {
    lineups_of(connection.as_ref()).unwrap()
}

fn guide(connection: &Arc<dyn Connection>) -> Arc<dyn GuideSource> {
    guide_source_of(connection.as_ref()).unwrap()
}

fn at(text: &str) -> jiff::Timestamp {
    text.parse().unwrap()
}

#[tokio::test]
async fn test_says_what_the_account_has() {
    let setup = setup().await;
    setup.fake.add_lineup("USA-OTA-60030");
    setup.fake.add_lineup("USA-IL57303-X");
    let id = setup.add(PASSWORD).await;
    let summary = setup.connections.open(id).await.unwrap();
    let facts: Vec<(String, Vec<String>)> =
        summary.facts.iter().map(|f| (f.key.clone(), f.values.values().cloned().collect())).collect();
    assert_eq!(
        facts,
        vec![
            ("schedulesdirect.lineups".into(), vec!["2".into()]),
            ("schedulesdirect.stations".into(), vec!["4".into()]),
            ("schedulesdirect.active_until".into(), vec!["2027-03-01".into()]),
        ]
    );
    let connection = setup.connections.get(id).unwrap();
    assert_eq!(connection.health().await, Health::Online);

    let channels = guide(&connection).guide_channels().await.unwrap();
    let wls = channels.iter().find(|c| c.id.as_str() == "19651").unwrap();
    assert_eq!(wls.call_sign.as_deref(), Some("WLSDT"));
    assert_eq!(wls.name, "WLS-DT");
    assert_eq!(wls.affiliate.as_deref(), Some("ABC"));
    assert_eq!(wls.numbers, vec!["507", "7.1"], "its number in each lineup, by lineup");
    assert!(wls.logo.as_ref().unwrap().as_str().contains("stationLogos/s10003_dark"), "the newer logos first");

    // As `live` matches a tuner's channels: by number, then call sign.
    let (found, by) = match_channel(&channels, Some("7-1"), "ABC 7").unwrap();
    assert_eq!((found.id.as_str(), by), ("19651", MatchedBy::Number));
    let (found, by) = match_channel(&channels, Some("47"), "WTTW-HD").unwrap();
    assert_eq!((found.id.as_str(), by), ("11299", MatchedBy::CallSign));
    assert_eq!(match_channel(&channels, Some("9"), "").unwrap().0.id.as_str(), "10000", "cable's 009 is 9");

    // The lineups are fetched again only when the service says they changed.
    let fetched = setup.fake.count("GET lineups/USA-OTA-60030");
    guide(&connection).guide_channels().await.unwrap();
    assert_eq!(setup.fake.count("GET lineups/USA-OTA-60030"), fetched);
}

#[tokio::test]
async fn only_the_passwords_sha1_is_sent_and_a_refusal_isnt_asked_again() {
    let setup = setup().await;
    setup.open().await;
    let bodies = setup.fake.bodies("POST token");
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].contains("\"password\":\"2f9e53"), "the SHA-1, in hex: {}", bodies[0]);
    assert!(!bodies[0].contains(PASSWORD), "never the password");

    let setup = self::setup().await;
    let id = setup.add("wrong").await;
    let err = setup.connections.open(id).await.unwrap_err();
    assert!(matches!(&err, OpenFailed::Open(e) if e.reason.key == "schedulesdirect.refused"), "{err:?}");
    assert!(!format!("{err:?}").contains("wrong"));
    // A health check retrying it doesn't sign in again for hours: each
    // sign-in counts against the account.
    setup.connections.open(id).await.unwrap_err();
    setup.connections.check_health().await;
    assert_eq!(setup.fake.sign_ins(), 1);
    setup.advance(Duration::from_secs(7 * 60 * 60));
    setup.connections.open(id).await.unwrap_err();
    assert_eq!(setup.fake.sign_ins(), 2, "asked again after a while");
}

#[tokio::test]
async fn a_token_is_kept_for_the_day_and_renewed() {
    let setup = setup().await;
    setup.fake.add_lineup("USA-OTA-60030");
    let (id, connection) = setup.open().await;
    let lineups = lineups(&connection);
    lineups.countries().await.unwrap();
    lineups.chosen().await.unwrap();
    assert_eq!(setup.fake.sign_ins(), 1, "one token, kept");

    // Reopening the connection keeps it.
    setup.connections.open(id).await.unwrap();
    assert_eq!(setup.fake.sign_ins(), 1);

    // The service forgets it: a new one, and the call goes through.
    setup.fake.expire_tokens();
    lineups.countries().await.unwrap();
    assert_eq!(setup.fake.sign_ins(), 2);

    // A day on, it's renewed before it's refused.
    setup.advance(DAY);
    let refused = setup.fake.requests().len();
    lineups.countries().await.unwrap();
    assert_eq!(setup.fake.sign_ins(), 3);
    assert_eq!(setup.fake.requests().len(), refused + 2, "a sign-in and the call, nothing refused");
}

#[tokio::test]
async fn a_lineup_is_found_added_and_removed() {
    let setup = setup().await;
    let (_, connection) = setup.open().await;
    let lineups = lineups(&connection);
    assert!(lineups.chosen().await.unwrap().is_empty(), "none yet");

    let countries = lineups.countries().await.unwrap();
    let usa = countries.iter().find(|c| c.code == "USA").unwrap();
    assert_eq!((usa.name.as_str(), usa.region.as_str()), ("United States", "North America"));
    assert!(countries.iter().any(|c| c.code == "BLZ" && c.one_postal_code));

    let headends = lineups.headends("USA", "60030").await.unwrap();
    let antenna = headends.iter().find(|h| h.transport.as_deref() == Some("Antenna")).unwrap();
    assert_eq!(antenna.lineups[0].id, "USA-OTA-60030");
    assert!(lineups.headends("USA", "99999").await.unwrap().is_empty());
    let asked = setup.fake.requests().len();
    let refused = |err: LineupsError| err.reason().key.clone();
    assert_eq!(refused(lineups.headends("USA", "60030&x=1").await.unwrap_err()), "schedulesdirect.postal_code_refused");
    assert_eq!(refused(lineups.headends("usa", "60030").await.unwrap_err()), "schedulesdirect.no_such_country");
    assert_eq!(refused(lineups.add("../status").await.unwrap_err()), "schedulesdirect.no_such_lineup");
    assert_eq!(setup.fake.requests().len(), asked, "never sent");
    assert_eq!(refused(lineups.headends("GBR", "SW1A").await.unwrap_err()), "schedulesdirect.no_such_country");

    let added = lineups.add("USA-OTA-60030").await.unwrap();
    assert_eq!(added.changes_remaining, Some(5));
    assert_eq!(setup.fake.lineups(), vec!["USA-OTA-60030"]);
    let chosen = lineups.chosen().await.unwrap();
    assert_eq!(chosen[0].transport.as_deref(), Some("Antenna"));
    assert_eq!(lineups.stations().await.unwrap().len(), 3, "the new lineup's stations, at once");
    assert_eq!(refused(lineups.add("USA-OTA-60030").await.unwrap_err()), "schedulesdirect.lineup_already_added");

    setup.fake.set_max_lineups(1);
    let err = lineups.add("USA-IL57303-X").await.unwrap_err();
    assert!(matches!(&err, LineupsError::Refused(r) if r.key == "schedulesdirect.lineups_full"), "{err:?}");
    setup.fake.set_changes_remaining(0);
    assert_eq!(refused(lineups.remove("USA-OTA-60030").await.unwrap_err()), "schedulesdirect.lineup_changes_used");
    setup.fake.set_changes_remaining(3);
    let removed = lineups.remove("USA-OTA-60030").await.unwrap();
    assert_eq!(removed.changes_remaining, Some(2), "sent as text on a delete");
    assert!(lineups.stations().await.unwrap().is_empty());
}

#[tokio::test]
async fn only_the_days_that_changed_are_fetched() {
    let setup = setup().await;
    setup.fake.add_lineup("USA-OTA-60030");
    let (_, connection) = setup.open().await;
    let guide = guide(&connection);
    let channels: Vec<GuideChannelId> = guide.guide_channels().await.unwrap().into_iter().map(|c| c.id).collect();
    let window = at("2026-11-27T00:00:00Z")..at("2026-11-30T00:00:00Z");
    let read = |window: std::ops::Range<jiff::Timestamp>| {
        let guide = guide.clone();
        let channels = channels.clone();
        async move {
            use futures_util::TryStreamExt;
            guide.programs(&channels, window).try_collect::<Vec<_>>().await.unwrap()
        }
    };

    let programs = read(window.clone()).await;
    assert_eq!(programs.len(), 3 * 3 * 4, "three stations, three days, four airings a day");
    assert_eq!(setup.fake.count("POST schedules"), 1);
    assert_eq!(setup.fake.count("POST programs"), 1);
    assert!(setup.fake.bodies("POST programs")[0].matches("\"").count() == 6, "three programs, each once");
    let simpsons = programs.iter().find(|p| p.program_id.as_deref() == Some("EP012599310061")).unwrap();
    assert_eq!(simpsons.title, "The Simpsons");
    assert_eq!(simpsons.episode_title.as_deref(), Some("Treehouse of Horror"));
    assert_eq!((simpsons.season, simpsons.episode), (Some(2), Some(3)));
    assert_eq!(simpsons.series_id.as_deref(), Some("SH012599310000"));
    assert_eq!(simpsons.original_air_date, Some(jiff::civil::date(1990, 10, 25)));
    assert_eq!(simpsons.kind, Some(ProgramKind::Episode));
    assert_eq!(simpsons.genres, vec!["Comedy", "Animated"]);
    assert_eq!(simpsons.ratings[0].code, "TVPG");
    assert!(!simpsons.new);
    let heat = programs.iter().find(|p| p.kind == Some(ProgramKind::Movie)).unwrap();
    assert_eq!((heat.title.as_str(), heat.year), ("Heat", Some(1995)));
    let first = programs.iter().find(|p| p.channel.as_str() == "11299").unwrap();
    assert_eq!(first.start, at("2026-11-27T00:00:00Z"));
    assert_eq!(first.title, "College Football");
    assert!(first.live && !simpsons.live, "as the airing says");

    // Nothing changed: the hashes alone are asked for.
    let again = read(window.clone()).await;
    assert_eq!(again, programs);
    assert_eq!(setup.fake.count("POST schedules/md5"), 2);
    assert_eq!(setup.fake.count("POST schedules"), 1);
    assert_eq!(setup.fake.count("POST programs"), 1);

    // One station's day changed: that day alone, and its new program alone.
    setup.fake.change_day("11299", "2026-11-28");
    let changed = read(window.clone()).await;
    assert_eq!(setup.fake.count("POST schedules"), 2);
    let asked: serde_json::Value = serde_json::from_str(setup.fake.bodies("POST schedules").last().unwrap()).unwrap();
    assert_eq!(asked, serde_json::json!([{ "stationID": "11299", "date": ["2026-11-28"] }]));
    assert_eq!(setup.fake.bodies("POST programs").last().unwrap(), "[\"EP012599310062\"]");
    let new = changed.iter().find(|p| p.program_id.as_deref() == Some("EP012599310062")).unwrap();
    assert!(new.new, "a first airing");
    assert_eq!((new.channel.as_str(), new.start), ("11299", at("2026-11-28T18:00:00Z")));
    assert_eq!(changed.len(), programs.len());

    // A window days ahead fetches nothing more, and keeps today's.
    read(at("2026-11-29T00:00:00Z")..at("2026-11-30T00:00:00Z")).await;
    let today = read(at("2026-11-27T12:00:00Z")..at("2026-11-27T13:00:00Z")).await;
    assert_eq!(today.len(), 3, "each station's noon");
    assert_eq!(setup.fake.count("POST schedules"), 2);

    // A window within the days kept gives what overlaps it.
    let evening = read(at("2026-11-28T17:00:00Z")..at("2026-11-28T19:00:00Z")).await;
    assert_eq!(evening.len(), 6, "each station's 12:00 and 18:00");
}

#[tokio::test]
async fn a_lapsed_account_shows_offline_and_the_guide_kept_lasts() {
    let setup = setup().await;
    setup.fake.add_lineup("USA-OTA-60030");
    let (_, connection) = setup.open().await;
    let guide = guide(&connection);
    let channels = vec![GuideChannelId("19651".into())];
    let window = at("2026-11-27T00:00:00Z")..at("2026-11-29T00:00:00Z");
    let collect = || async {
        use futures_util::TryStreamExt;
        guide.programs(&channels, window.clone()).try_collect::<Vec<_>>().await
    };
    let kept = collect().await.unwrap();
    assert_eq!(kept.len(), 8);

    setup.fake.set_expires("2026-11-27T18:00:00Z");
    setup.fake.set_lapsed(true);
    setup.advance(Duration::from_secs(8 * 60 * 60));
    let health = connection.health().await;
    assert!(
        matches!(&health, Health::Offline { reason, .. } if reason.key == "schedulesdirect.lapsed" && reason.values["date"] == "2026-11-27"),
        "{health:?}"
    );
    assert_eq!(collect().await.unwrap(), kept, "the guide it has, while it lasts");
    let later = at("2026-12-20T00:00:00Z")..at("2026-12-21T00:00:00Z");
    let ran_out = {
        use futures_util::TryStreamExt;
        guide.programs(&channels, later).try_collect::<Vec<_>>().await
    };
    assert!(
        matches!(&ran_out, Err(live_api::GuideError::Refused(r)) if r.key == "schedulesdirect.lapsed"),
        "{ran_out:?}"
    );
    let err = lineups(&connection).countries().await.unwrap_err();
    assert!(matches!(&err, LineupsError::Refused(r) if r.key == "schedulesdirect.lapsed"), "{err:?}");

    // A lapsed account still opens, and says so.
    let id = setup.add(PASSWORD).await;
    let summary = setup.connections.open(id).await.unwrap();
    assert!(summary.facts.iter().any(|f| f.key == "schedulesdirect.lapsed"), "{summary:?}");
}

#[tokio::test]
async fn an_account_ending_soon_is_degraded_and_a_busy_service_waits() {
    let setup = setup().await;
    setup.fake.set_expires("2026-12-01T00:00:00Z");
    let (_, connection) = setup.open().await;
    let health = connection.health().await;
    assert!(matches!(&health, Health::Degraded { reason } if reason.key == "schedulesdirect.expiring"), "{health:?}");

    setup.fake.set_busy(true);
    let err = lineups(&connection).countries().await.unwrap_err();
    assert!(matches!(&err, LineupsError::Unavailable(r) if r.key == "schedulesdirect.busy"), "{err:?}");
}

#[tokio::test]
async fn the_budget_holds_the_requests_a_day() {
    let limits = Limits { per_window: 3, window: DAY, at_once: 2 };
    let setup = setup_with(Some(limits)).await;
    // Signing in and the status: two.
    let (_, connection) = setup.open().await;
    let lineups = lineups(&connection);
    lineups.countries().await.unwrap();
    let asked = setup.fake.requests().len();
    assert_eq!(asked, 3);
    let held = tokio::time::timeout(Duration::from_millis(300), lineups.countries()).await;
    assert!(held.is_err(), "the fourth waits for the next day");
    assert_eq!(setup.fake.requests().len(), asked, "and isn't sent");

    setup.advance(DAY);
    lineups.countries().await.unwrap();
    assert_eq!(setup.fake.requests().len(), asked + 2, "a new day's token, and the call");
}

#[tokio::test]
async fn a_change_that_doesnt_open_leaves_the_open_connection_working() {
    let setup = setup().await;
    let (id, connection) = setup.open().await;
    let wrong = serde_json::json!({ "password": "wrong" });
    setup.connections.change(id, None, wrong).await.unwrap_err();
    assert!(lineups(&connection).countries().await.is_ok(), "its own credentials, and its token");
    assert!(lineups(&setup.connections.get(id).unwrap()).countries().await.is_ok());
}

#[tokio::test]
async fn an_offline_service_is_left_alone_for_an_hour_and_the_guide_kept_still_opens() {
    let setup = setup().await;
    setup.fake.add_lineup("USA-OTA-60030");
    let (id, connection) = setup.open().await;
    let channels = vec![GuideChannelId("19651".into())];
    {
        use futures_util::TryStreamExt;
        let window = at("2026-11-27T00:00:00Z")..at("2026-11-28T00:00:00Z");
        guide(&connection).programs(&channels, window).try_collect::<Vec<_>>().await.unwrap();
    }

    setup.fake.set_offline(true);
    let err = lineups(&connection).countries().await.unwrap_err();
    assert_eq!(err.reason().key, "schedulesdirect.service_offline");
    setup.fake.set_offline(false);
    let asked = setup.fake.requests().len();
    assert!(lineups(&connection).countries().await.is_err(), "not asked again within the hour");
    assert_eq!(setup.fake.requests().len(), asked);
    setup.advance(Duration::from_secs(61 * 60));
    assert!(lineups(&connection).countries().await.is_ok());

    // Down when the server starts: the connection with a guide kept opens,
    // and serves it; a new one doesn't.
    setup.fake.set_offline(true);
    setup.advance(Duration::from_secs(24 * 60 * 60));
    let summary = setup.connections.open(id).await.unwrap();
    assert_eq!(summary.facts[0].key, "schedulesdirect.service_offline");
    let reopened = setup.connections.get(id).unwrap();
    let stations = guide(&reopened).guide_channels().await.unwrap();
    assert_eq!(stations.len(), 3, "the lineups kept");
    {
        use futures_util::TryStreamExt;
        let window = at("2026-11-27T12:00:00Z")..at("2026-11-27T13:00:00Z");
        let kept = guide(&reopened).programs(&channels, window).try_collect::<Vec<_>>().await.unwrap();
        assert_eq!(kept.len(), 1, "the guide kept");
    }
    let fresh = setup.add(PASSWORD).await;
    let err = setup.connections.open(fresh).await.unwrap_err();
    assert!(matches!(&err, OpenFailed::Open(e) if e.reason.key == "schedulesdirect.service_offline"), "{err:?}");
}

/// Passes with threads that fill and empty the heap all the while.
#[test]
#[ignore = "a trial's"]
fn trial_child() {
    for thread in 0..8usize {
        std::thread::spawn(move || {
            loop {
                let kept: Vec<Vec<u8>> = (0..6000).map(|n| vec![1u8; 16 * ((n + thread) % 24 + 1)]).collect();
                std::hint::black_box(kept);
            }
        });
    }
    std::thread::sleep(Duration::from_millis(15));
}

/// Runs the one above over and over, and counts those that don't end.
#[test]
#[ignore = "a trial's"]
fn trial_drive() {
    let until = std::time::Instant::now() + Duration::from_secs(240);
    let counts: Vec<[usize; 3]> = std::thread::scope(|scope| {
        let runners: Vec<_> = (0..6)
            .map(|_| {
                scope.spawn(|| {
                    let [mut runs, mut hung, mut bad] = [0; 3];
                    while std::time::Instant::now() < until {
                        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                            .args(["--exact", "--ignored", "schedulesdirect::trial_child"])
                            .stdout(std::process::Stdio::null())
                            .spawn()
                            .unwrap();
                        runs += 1;
                        let started = std::time::Instant::now();
                        loop {
                            if let Some(status) = child.try_wait().unwrap() {
                                bad += usize::from(!status.success());
                                break;
                            }
                            if started.elapsed() > Duration::from_secs(20) {
                                hung += 1;
                                child.kill().unwrap();
                                child.wait().unwrap();
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(3));
                        }
                    }
                    [runs, hung, bad]
                })
            })
            .collect();
        runners.into_iter().map(|runner| runner.join().unwrap()).collect()
    });
    let sum = |n: usize| counts.iter().map(|count| count[n]).sum::<usize>();
    println!("RESULT started {}, hung {}, other exit codes {}", sum(0), sum(1), sum(2));
}
