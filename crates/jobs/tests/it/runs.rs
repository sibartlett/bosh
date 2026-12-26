//! The record of what background work did: a row per run, how it ended,
//! what it counted; checks that found nothing kept only as a time; pruning;
//! and the sums Tasks shows.

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use context::{Context, ManualClock, SeededRandom};
use jobs::{
    ATTEMPTS, BoxFuture, Class, CpuPool, Done, Handler, JobCx, JobError, Jobs, KindState, Outcome, Retried, RunFilter,
    Schedule, Sources, StopWhy,
};

#[test]
fn a_count_in_a_summary_is_one_or_many_and_grouped() {
    let files = |n| jobs::counted(n, "file", "files");
    let said = [0, 1, 2, 999, 1_000, 12_345, 1_234_567].map(files);
    assert_eq!(said, ["0 files", "1 file", "2 files", "999 files", "1,000 files", "12,345 files", "1,234,567 files"]);
}

/// A backlog of `items`, done one at a time while it's quiet, going on
/// from its checkpoint; and other subjects that do as their names say.
struct Backlog {
    items: u64,
    quiet: AtomicBool,
    /// Items done in all, across runs.
    made: AtomicU64,
    /// Subjects that hold until they're asked to stop.
    holding: Mutex<Vec<String>>,
}

impl Backlog {
    fn new(items: u64) -> Arc<Self> {
        Arc::new(Self { items, quiet: AtomicBool::new(true), made: AtomicU64::new(0), holding: Mutex::new(Vec::new()) })
    }
}

impl Handler for Backlog {
    fn kind(&self) -> &'static str {
        "test.work"
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            match job.subject.as_str() {
                "backlog" => {
                    let mut at = job.checkpoint.as_deref().map_or(0, |c| u64::from(c.first().copied().unwrap_or(0)));
                    while at < self.items {
                        if !self.quiet.load(Ordering::Relaxed) {
                            job.stopped_for(StopWhy::QuietHours);
                            job.checkpoint(&[u8::try_from(at).unwrap()]).await?;
                            return Ok(Done::Stopped);
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                        at += 1;
                        self.made.fetch_add(1, Ordering::Relaxed);
                        job.done(1);
                    }
                    Ok(Done::Finished)
                }
                "counts" => {
                    job.done(3);
                    job.failed(1);
                    job.skipped(2);
                    job.summary("3 made,\n1 failed");
                    Ok(Done::Finished)
                }
                // A guide that isn't there; and one whose reason would tell where it is.
                "no guide" => {
                    job.failed_because("live.not_found");
                    Ok(Done::Finished)
                }
                "told" => {
                    job.failed_because("no answer from http://tv.example/guide.xml?password=hunter2");
                    Ok(Done::Finished)
                }
                "nothing" => {
                    job.nothing_to_do();
                    Ok(Done::Finished)
                }
                "silent" | "check" => Ok(Done::Finished),
                "found" => {
                    job.done(1);
                    Ok(Done::Finished)
                }
                "flaky" => Err(JobError::retry("the provider is down")),
                "fatal" => Err(JobError::give_up("it isn't media")),
                "held" => {
                    job.waiting_for("plex");
                    Ok(Done::Held(Duration::from_secs(60)))
                }
                "held_after_work" => {
                    job.done(2);
                    job.waiting_for("plex");
                    Ok(Done::Held(Duration::from_secs(60)))
                }
                "held_unnamed" => {
                    job.skipped(1);
                    job.waiting_for("Plex!");
                    Ok(Done::Held(Duration::from_secs(60)))
                }
                subject => {
                    while self.holding.lock().unwrap().iter().any(|h| h == subject) {
                        if job.should_stop() {
                            return Ok(Done::Stopped);
                        }
                        tokio::time::sleep(Duration::from_millis(5)).await;
                    }
                    Ok(Done::Finished)
                }
            }
        })
    }

    fn is_backlog(&self, subject: &str) -> bool {
        subject == "backlog"
    }

    fn next_time<'a>(&'a self, now: i64) -> BoxFuture<'a, Option<i64>> {
        Box::pin(async move { Some(now + 5 * HOUR) })
    }
}

const HOUR: i64 = 3_600_000;
const START: u64 = 1_795_000_000;

struct Setup {
    _dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    context: Context,
    db: db::Db,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(START));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(5)));
    Setup { _dir: dir, clock, context, db }
}

fn check_schedule() -> Schedule {
    Schedule {
        name: "test.check".into(),
        every: Duration::from_secs(60),
        kind: "test.work",
        subject: "check".into(),
        class: Class::Upkeep,
        check: true,
    }
}

impl Setup {
    fn now(&self) -> i64 {
        let since = self.context.clock().now().duration_since(std::time::UNIX_EPOCH).unwrap();
        i64::try_from(since.as_millis()).unwrap()
    }

    fn jobs(&self, handler: Arc<Backlog>) -> Jobs {
        Jobs::builder(self.context.clone(), self.db.clone())
            .handler(handler)
            .schedule(check_schedule())
            .cpu(CpuPool::new(1))
            .build()
    }
}

struct Running(Jobs, Option<tokio::task::JoinHandle<()>>);

impl Running {
    fn start(jobs: &Jobs) -> Self {
        let runner = jobs.clone();
        Self(jobs.clone(), Some(tokio::spawn(async move { runner.run().await.unwrap() })))
    }

    async fn stop(mut self) {
        self.0.stop();
        if let Some(task) = self.1.take() {
            tokio::time::timeout(Duration::from_secs(15), task).await.unwrap().unwrap();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.stop();
    }
}

async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..500 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting until {what}");
}

async fn all_runs(jobs: &Jobs) -> Vec<jobs::Run> {
    let mut runs = jobs.runs(&RunFilter::default(), 200).await.unwrap();
    runs.reverse();
    runs
}

async fn run_of(jobs: &Jobs, subject: &str) -> Option<jobs::Run> {
    all_runs(jobs).await.into_iter().find(|r| r.subject == subject)
}

#[tokio::test]
async fn each_run_is_kept_with_how_it_ended_and_what_it_counted() {
    let s = setup().await;
    let handler = Backlog::new(0);
    let jobs = s.jobs(handler.clone());
    let running = Running::start(&jobs);
    for subject in ["counts", "flaky", "fatal", "held_after_work", "silent"] {
        jobs.queue("test.work", subject, Class::New, false).await.unwrap();
    }
    until("five runs", async || all_runs(&jobs).await.len() == 5).await;

    let counts = run_of(&jobs, "counts").await.unwrap();
    assert_eq!(counts.outcome, Outcome::Finished);
    assert_eq!((counts.done, counts.failed, counts.skipped), (3, 1, 2));
    assert_eq!(counts.summary.as_deref(), Some("3 made, 1 failed"), "one line");
    assert_eq!(counts.class, Class::New);
    assert!(counts.ended >= counts.started);

    let flaky = run_of(&jobs, "flaky").await.unwrap();
    assert_eq!((flaky.outcome, flaky.error.as_deref()), (Outcome::Failed, Some("the provider is down")));
    let fatal = run_of(&jobs, "fatal").await.unwrap();
    assert_eq!((fatal.outcome, fatal.error.as_deref()), (Outcome::GaveUp, Some("it isn't media")));
    // Held having done something: listed, with what it waits for.
    let held = run_of(&jobs, "held_after_work").await.unwrap();
    assert_eq!((held.outcome, held.done, held.waiting_for.as_deref()), (Outcome::Waiting, 2, Some("plex")));
    assert_eq!(counts.waiting_for, None, "only a waiting run waits for something");
    // A job that says nothing still has its run: timing and outcome.
    let silent = run_of(&jobs, "silent").await.unwrap();
    assert_eq!((silent.outcome, silent.done, silent.summary), (Outcome::Finished, 0, None));

    // Failures only: runs that failed, and the run with an item that did.
    let failures = RunFilter { failures: true, ..RunFilter::default() };
    let mut failed: Vec<String> = jobs.runs(&failures, 10).await.unwrap().into_iter().map(|r| r.subject).collect();
    failed.sort();
    assert_eq!(failed, ["counts", "fatal", "flaky"]);
    let other = RunFilter { kind: Some("test.other".into()), ..RunFilter::default() };
    assert!(jobs.runs(&other, 10).await.unwrap().is_empty());
    running.stop().await;
}

#[tokio::test]
async fn a_run_that_could_not_do_its_one_thing_keeps_why_as_a_key_alone() {
    let s = setup().await;
    let jobs = s.jobs(Backlog::new(0));
    let running = Running::start(&jobs);
    for subject in ["no guide", "told"] {
        jobs.queue("test.work", subject, Class::New, false).await.unwrap();
        until("it's recorded", async || run_of(&jobs, subject).await.is_some()).await;
    }
    let run = run_of(&jobs, "no guide").await.unwrap();
    assert_eq!((run.outcome, run.failed, run.error.as_deref()), (Outcome::Finished, 1, Some("live.not_found")));
    let run = run_of(&jobs, "told").await.unwrap();
    assert_eq!((run.outcome, run.failed, run.error), (Outcome::Finished, 1, None), "never where it was read from");
    running.stop().await;
}

#[tokio::test]
async fn the_last_failure_is_kept_as_given_up() {
    let s = setup().await;
    let jobs = s.jobs(Backlog::new(0));
    let running = Running::start(&jobs);
    jobs.queue("test.work", "flaky", Class::New, false).await.unwrap();
    for attempt in 1..ATTEMPTS {
        until("the next failure", async || all_runs(&jobs).await.len() == usize::try_from(attempt).unwrap()).await;
        s.clock.advance(jobs::retry_delay(attempt));
        jobs.wake();
    }
    until("given up", async || all_runs(&jobs).await.len() == usize::try_from(ATTEMPTS).unwrap()).await;
    let outcomes: Vec<Outcome> = all_runs(&jobs).await.iter().map(|r| r.outcome).collect();
    assert!(outcomes[..outcomes.len() - 1].iter().all(|o| *o == Outcome::Failed));
    assert_eq!(outcomes.last(), Some(&Outcome::GaveUp));
    running.stop().await;
}

#[tokio::test]
async fn a_backlog_stopped_at_quiet_hours_end_is_one_run_and_the_next_night_another() {
    let s = setup().await;
    let handler = Backlog::new(200);
    let jobs = s.jobs(handler.clone());
    jobs.quiet_hours(true);
    let running = Running::start(&jobs);
    jobs.queue("test.work", "backlog", Class::Idle, false).await.unwrap();
    until("the backlog is under way", async || handler.made.load(Ordering::Relaxed) >= 5).await;
    // Quiet hours end: it stops of its own accord.
    // The queue first, so it doesn't start the backlog again meanwhile.
    jobs.quiet_hours(false);
    handler.quiet.store(false, Ordering::Relaxed);
    until("the night's run is kept", async || all_runs(&jobs).await.len() == 1).await;
    let night = all_runs(&jobs).await.remove(0);
    assert_eq!((night.outcome, night.stopped_for), (Outcome::Stopped, Some(StopWhy::QuietHours)));
    let first = night.done;
    assert_eq!(first, handler.made.load(Ordering::Relaxed));
    assert_eq!(night.class, Class::Idle);

    // The next night it goes on from where it stopped, as a run of its own.
    s.clock.advance(Duration::from_secs(20 * 3600));
    handler.quiet.store(true, Ordering::Relaxed);
    jobs.quiet_hours(true);
    until("the next night's run is kept", async || all_runs(&jobs).await.len() == 2).await;
    let runs = all_runs(&jobs).await;
    assert_eq!(runs[1].outcome, Outcome::Finished);
    assert_eq!(runs[1].stopped_for, None);
    assert_eq!(first + runs[1].done, 200, "each night counts what it did");
    assert_eq!(runs[0].job, runs[1].job, "both runs of the one job");
    assert!(runs[1].started >= runs[0].ended + 20 * HOUR);
    running.stop().await;
}

#[tokio::test]
async fn a_run_stopped_for_playback_or_by_the_queue_says_so() {
    let s = setup().await;
    let handler = Backlog::new(0);
    handler.holding.lock().unwrap().extend(["idle".to_owned(), "end".to_owned()]);
    let jobs = s.jobs(handler.clone());
    jobs.quiet_hours(true);
    let running = Running::start(&jobs);
    jobs.queue("test.work", "idle", Class::Idle, false).await.unwrap();
    until("idle runs", async || jobs.overview(0).await.unwrap().running.len() == 1).await;
    jobs.playing(true);
    until("stopped", async || run_of(&jobs, "idle").await.is_some()).await;
    let idle = run_of(&jobs, "idle").await.unwrap();
    assert_eq!((idle.outcome, idle.stopped_for), (Outcome::Stopped, Some(StopWhy::Playback)));
    jobs.playing(false);

    // Canceled while it runs.
    jobs.queue("test.work", "end", Class::New, false).await.unwrap();
    until("end runs", async || jobs.overview(0).await.unwrap().running.iter().any(|r| r.subject == "end")).await;
    let id = jobs.overview(0).await.unwrap().running.into_iter().find(|r| r.subject == "end").unwrap().id;
    jobs.cancel(id).await.unwrap();
    until("canceled", async || run_of(&jobs, "end").await.is_some()).await;
    assert_eq!(run_of(&jobs, "end").await.unwrap().outcome, Outcome::Canceled);
    running.stop().await;
}

#[tokio::test]
async fn checks_that_find_nothing_keep_only_a_time() {
    let s = setup().await;
    let jobs = s.jobs(Backlog::new(0));
    let running = Running::start(&jobs);
    // The runner reads its start before the clock moves.
    tokio::time::sleep(Duration::from_millis(100)).await;
    // The check every minute, many times over.
    for _ in 0..5 {
        s.clock.advance(Duration::from_secs(61));
        jobs.wake();
        let at = s.now();
        until("the check ran", async || {
            let summaries = jobs.kind_summaries().await.unwrap();
            summaries[0].last_checked.is_some_and(|c| c >= at)
        })
        .await;
    }
    // A run that says it found nothing isn't kept either.
    jobs.queue("test.work", "nothing", Class::New, false).await.unwrap();
    jobs.queue("test.work", "found", Class::New, false).await.unwrap();
    until("found is kept", async || run_of(&jobs, "found").await.is_some()).await;
    let runs = all_runs(&jobs).await;
    assert_eq!(runs.len(), 1, "only the run that found something: {runs:?}");
    running.stop().await;
}

#[tokio::test]
async fn a_run_that_only_waited_is_counted_as_a_check() {
    let s = setup().await;
    // No schedule's checks to count alongside.
    let jobs = Jobs::builder(s.context.clone(), s.db.clone()).handler(Backlog::new(0)).cpu(CpuPool::new(1)).build();
    let running = Running::start(&jobs);
    // Held having done nothing, as a move waiting for Plex every minute:
    // not listed, but counted with the day's checks.
    jobs.queue("test.work", "held", Class::New, false).await.unwrap();
    until("the wait is counted", async || {
        jobs.stats(1).await.unwrap().iter().any(|k| k.kind == "test.work" && k.checks >= 1)
    })
    .await;
    // Held having counted something: listed, with a name that isn't one
    // kept as none.
    jobs.queue("test.work", "held_unnamed", Class::New, false).await.unwrap();
    until("the run is kept", async || run_of(&jobs, "held_unnamed").await.is_some()).await;
    let runs = all_runs(&jobs).await;
    assert_eq!(runs.len(), 1, "only the wait that did something: {runs:?}");
    assert_eq!((runs[0].outcome, runs[0].waiting_for.as_deref()), (Outcome::Waiting, None));
    let stats = jobs.stats(1).await.unwrap();
    let work = stats.iter().find(|k| k.kind == "test.work").unwrap();
    assert_eq!((work.runs, work.checks), (1, 1));
    running.stop().await;
}

#[tokio::test]
async fn runs_are_pruned_after_30_days() {
    let s = setup().await;
    let jobs = s.jobs(Backlog::new(0));
    let running = Running::start(&jobs);
    jobs.queue("test.work", "silent", Class::New, false).await.unwrap();
    until("old run", async || all_runs(&jobs).await.len() == 1).await;
    s.clock.advance(Duration::from_secs(29 * 24 * 3600));
    jobs.queue("test.work", "found", Class::New, false).await.unwrap();
    until("new run", async || all_runs(&jobs).await.len() == 2).await;
    s.clock.advance(Duration::from_secs(2 * 24 * 3600));
    assert_eq!(jobs.prune_runs().await.unwrap(), 1);
    let left: Vec<String> = all_runs(&jobs).await.into_iter().map(|r| r.subject).collect();
    assert_eq!(left, ["found"]);
    running.stop().await;
}

/// A run kept as if a backlog's job had made it: when it started, how it
/// ended, and the items it named, `true` for one it couldn't do.
async fn kept(s: &Setup, id: u128, job: u128, started: i64, outcome: &str, items: &[(u128, bool)]) {
    kept_of(s, ("test.work", "backlog"), id, job, started, outcome, items).await;
}

/// The same, of a job of another kind and subject.
async fn kept_of(
    s: &Setup,
    of: (&str, &str),
    id: u128,
    job: u128,
    started: i64,
    outcome: &str,
    items: &[(u128, bool)],
) {
    let count = |failed: bool| i64::try_from(items.iter().filter(|i| i.1 == failed).count()).unwrap();
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO job_runs (id, job_id, kind, subject, class, started, ended, outcome, done, failed, skipped)
         VALUES (?1, ?2, ?9, ?10, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
    )
    .bind(uuid::Uuid::from_u128(id))
    .bind(uuid::Uuid::from_u128(job))
    .bind(Class::Idle.number())
    .bind(started)
    .bind(started + 60_000)
    .bind(outcome)
    .bind(count(false))
    .bind(count(true))
    .bind(of.0)
    .bind(of.1)
    .execute(&mut *tx)
    .await
    .unwrap();
    for (n, (item, failed)) in (0_i64..).zip(items) {
        sqlx::query("INSERT INTO job_run_items (run_id, item, n, error) VALUES (?1, ?2, ?3, ?4)")
            .bind(uuid::Uuid::from_u128(id))
            .bind(uuid::Uuid::from_u128(*item))
            .bind(n)
            .bind(failed.then_some("it can't be read"))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn a_nights_count_has_an_item_several_of_its_runs_named_once_as_the_last_had_it() {
    let s = setup().await;
    let jobs = s.jobs(Backlog::new(0));
    // The clock starts at 11:06 AM, in the night that began at noon the day before.
    let night = s.now() - 10 * HOUR;
    let (done, failed) = (false, true);
    // Film 1 is made twice, 2 can't be twice, 3 is made once it's tried again, 4 once made can't be.
    kept(&s, 1, 100, night, "stopped", &[(1, done), (2, failed), (3, failed), (4, done), (5, done)]).await;
    kept(&s, 2, 100, night + HOUR, "finished", &[(1, done), (2, failed), (3, done), (4, failed), (6, done)]).await;
    // Not counted against it: another job's, the next night's, and a run that failed.
    kept(&s, 3, 200, night + HOUR, "finished", &[(5, done)]).await;
    kept(&s, 4, 100, night + 2 * HOUR, "failed", &[(6, done)]).await;
    kept(&s, 5, 100, night - 24 * HOUR, "finished", &[(1, done), (5, done)]).await;

    let runs = all_runs(&jobs).await;
    let again = jobs.named_again(&runs).await.unwrap();
    assert_eq!(again.len(), 1, "{again:?}");
    let items = [1, 2, 3, 4].map(uuid::Uuid::from_u128).into();
    assert_eq!(again[&uuid::Uuid::from_u128(1)], jobs::Again { done: 2, failed: 2, items });
    // Known of the first run without the later one being asked about: they can be on two pages.
    let first: Vec<_> = runs.into_iter().filter(|r| r.id == uuid::Uuid::from_u128(1)).collect();
    assert_eq!(jobs.named_again(&first).await.unwrap(), again);
    assert!(jobs.named_again(&[]).await.unwrap().is_empty());

    let stats = jobs.stats(7).await.unwrap().remove(0);
    // Run 1's failures are run 2's to tell; run 4 failed itself.
    assert_eq!((stats.runs, stats.failed_runs), (5, 2));
    let nights = stats.nights.unwrap();
    // Job 100's 1, 3, 5 and 6 made, 2 and 4 not; job 200's 5; and the failed run's 6.
    assert_eq!((nights[6].runs, nights[6].done, nights[6].failed), (4, 6, 2));
    assert_eq!((nights[5].runs, nights[5].done, nights[5].failed), (1, 2, 0));
}

#[tokio::test]
async fn kinds_are_summed_up_with_their_last_run_and_next_time() {
    let s = setup().await;
    let handler = Backlog::new(0);
    let jobs = s.jobs(handler.clone());
    let running = Running::start(&jobs);
    jobs.queue("test.work", "counts", Class::New, false).await.unwrap();
    until("a run", async || !all_runs(&jobs).await.is_empty()).await;
    let now = s.now();
    let summary = jobs.kind_summaries().await.unwrap().remove(0);
    assert_eq!(summary.kind, "test.work");
    assert_eq!(summary.state, KindState::Idle);
    assert_eq!(summary.last_run.unwrap().summary.as_deref(), Some("3 made, 1 failed"));
    assert_eq!(summary.next, Some(now + 5 * HOUR), "its own next time, not the check's");
    assert!(summary.next_check.is_some_and(|at| at <= now + 60_000));

    // Coming up tells the checks from what's worth saying.
    let coming = jobs.overview(0).await.unwrap().coming;
    assert_eq!(coming.iter().filter(|c| c.check).count(), 1);
    assert!(coming.iter().any(|c| !c.check && c.at == now + 5 * HOUR));

    // Paused, then a job waiting out a failure.
    jobs.pause("test.work", None).await.unwrap();
    assert_eq!(jobs.kind_summaries().await.unwrap()[0].state, KindState::Paused);
    jobs.resume("test.work").await.unwrap();
    jobs.queue("test.work", "flaky", Class::New, false).await.unwrap();
    until("retrying", async || jobs.kind_summaries().await.unwrap()[0].state == KindState::Retrying).await;

    // The stats: today's items, and the failure.
    let stats = jobs.stats(7).await.unwrap();
    assert_eq!(stats.len(), 1);
    let work = &stats[0];
    // Both runs had failures: the flaky one's, and an item of the other's.
    assert_eq!((work.runs, work.failed_runs, work.done, work.failed), (2, 2, 3, 1));
    assert_eq!(work.days.len(), 7);
    assert_eq!(work.days[6].done, 3, "today");
    assert!(work.nights.is_none(), "no backlog in quiet hours");

    // Busy minutes: the runs went in this minute.
    let busy = jobs.busy_minutes(&[now - HOUR, now - 60_000]).await.unwrap();
    assert_eq!(busy, [0, 1]);
    running.stop().await;
}

/// Reads guides, each with runs of its own.
struct Guides {
    there: Mutex<Vec<&'static str>>,
    unreadable: Mutex<Vec<&'static str>>,
}

impl Handler for Guides {
    fn kind(&self) -> &'static str {
        "test.guides"
    }

    fn sources<'a>(&'a self) -> BoxFuture<'a, Result<Option<Sources>, String>> {
        let there = self.there.lock().unwrap().iter().map(|g| (*g).to_owned()).collect();
        Box::pin(std::future::ready(Ok(Some(Sources::ByLastRun(there)))))
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            if self.unreadable.lock().unwrap().contains(&job.subject.as_str()) {
                job.failed_because("live.not_found");
            } else {
                job.done(1);
            }
            Ok(Done::Finished)
        })
    }
}

#[tokio::test]
async fn a_source_whose_last_run_failed_is_said_whatever_ran_after_it() {
    let s = setup().await;
    let guides = Arc::new(Guides { there: Mutex::new(vec!["a", "b", "new"]), unreadable: Mutex::new(vec!["a", "b"]) });
    let jobs = Jobs::builder(s.context.clone(), s.db.clone())
        .handler(guides.clone())
        .handler(Backlog::new(0))
        .cpu(CpuPool::new(1))
        .build();
    let running = Running::start(&jobs);
    let read = async |subject: &str| {
        let before = all_runs(&jobs).await.len();
        s.clock.advance(Duration::from_secs(1));
        jobs.queue("test.guides", subject, Class::New, false).await.unwrap();
        until("it's read", async || all_runs(&jobs).await.len() > before).await;
    };
    let failing = async || {
        let kinds = jobs.kind_summaries().await.unwrap();
        let runs = kinds.iter().find(|k| k.kind == "test.guides").unwrap().failing.clone().unwrap();
        runs.into_iter().map(|f| f.run.subject).collect::<Vec<_>>()
    };
    assert_eq!(failing().await, [""; 0], "none read yet");
    read("a").await;
    read("b").await;
    assert_eq!(failing().await, ["b", "a"], "the latest first");

    // Another read, and the same one's canceled, change nothing.
    guides.unreadable.lock().unwrap().retain(|g| *g != "b");
    read("b").await;
    kept_of(&s, ("test.guides", "a"), 9, 9, s.now(), "canceled", &[]).await;
    s.clock.advance(Duration::from_secs(120));
    assert_eq!(failing().await, ["a"]);

    // Read again, or gone.
    guides.unreadable.lock().unwrap().clear();
    read("a").await;
    assert_eq!(failing().await, [""; 0]);
    guides.unreadable.lock().unwrap().push("a");
    read("a").await;
    assert_eq!(failing().await, ["a"]);
    guides.there.lock().unwrap().retain(|g| *g != "a");
    assert_eq!(failing().await, [""; 0]);

    // A kind with no such sources has its last run alone.
    let kinds = jobs.kind_summaries().await.unwrap();
    assert!(kinds.iter().find(|k| k.kind == "test.work").unwrap().failing.is_none());
    running.stop().await;
}

/// Does more films than a run keeps, one of them twice.
struct Thousands;

impl Handler for Thousands {
    fn kind(&self) -> &'static str {
        "test.thousands"
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let films = u128::try_from(jobs::DONE_KEPT).unwrap() + 5;
            for item in 1..=films {
                job.item_done(uuid::Uuid::from_u128(item));
            }
            job.item_failed(uuid::Uuid::from_u128(2), "it can't be read");
            Ok(Done::Finished)
        })
    }
}

#[tokio::test]
async fn a_run_keeps_thousands_of_the_items_it_did() {
    let s = setup().await;
    let jobs = Jobs::builder(s.context.clone(), s.db.clone()).handler(Arc::new(Thousands)).cpu(CpuPool::new(1)).build();
    let running = Running::start(&jobs);
    jobs.queue("test.thousands", "", Class::Upkeep, false).await.unwrap();
    until("the run is kept", async || !all_runs(&jobs).await.is_empty()).await;
    let run = all_runs(&jobs).await.remove(0).id;
    let (_, items) = jobs.run_items(run).await.unwrap().unwrap();
    assert_eq!(items.len(), jobs::DONE_KEPT);
    // In the order it named them, one named twice as it was the last time.
    let ids: Vec<u128> = items.iter().take(3).map(|i| i.id.as_u128()).collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(items[1].error.as_deref(), Some("it can't be read"));
    assert!(items.iter().filter(|i| i.error.is_some()).count() == 1);
    running.stop().await;
}

/// Fails at films 1 and 2, of which only 1 still waits on its failure.
struct Unreadable;

impl Handler for Unreadable {
    fn kind(&self) -> &'static str {
        "test.unreadable"
    }

    fn retries_items(&self) -> bool {
        true
    }

    fn retry_item<'a>(&'a self, _: &'a Jobs, item: uuid::Uuid) -> BoxFuture<'a, Result<Retried, String>> {
        let waits = item == uuid::Uuid::from_u128(1);
        Box::pin(std::future::ready(Ok(if waits { Retried::Queued } else { Retried::Settled })))
    }

    fn still_failed<'a>(&'a self, items: &'a [uuid::Uuid]) -> BoxFuture<'a, Result<HashSet<uuid::Uuid>, String>> {
        let one = items.iter().copied().filter(|&item| item == uuid::Uuid::from_u128(1)).collect();
        Box::pin(std::future::ready(Ok(one)))
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            for item in [1, 2] {
                job.item_failed(uuid::Uuid::from_u128(item), "it can't be read");
            }
            Ok(Done::Finished)
        })
    }
}

#[tokio::test]
async fn a_failed_item_is_marked_tried_again_only_if_it_was() {
    let s = setup().await;
    let jobs =
        Jobs::builder(s.context.clone(), s.db.clone()).handler(Arc::new(Unreadable)).cpu(CpuPool::new(1)).build();
    let running = Running::start(&jobs);
    jobs.queue("test.unreadable", "", Class::Upkeep, false).await.unwrap();
    until("the run is kept", async || !all_runs(&jobs).await.is_empty()).await;
    let run = all_runs(&jobs).await.remove(0).id;
    let marked = async || {
        let (_, items) = jobs.run_items(run).await.unwrap().unwrap();
        items.iter().map(|i| i.retried).collect::<Vec<_>>()
    };

    let (one, two) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
    assert_eq!(jobs.still_failed("test.unreadable", &[one, two]).await.unwrap(), HashSet::from([one]));
    assert!(jobs.still_failed("test.other", &[one]).await.unwrap().is_empty(), "a kind that can't try them again");
    assert_eq!(jobs.retry_items(run, Some(two)).await.unwrap(), Some([(Retried::Settled, 1)].into()));
    assert_eq!(marked().await, [false, false], "done or gone since: not tried");
    let came_of = [(Retried::Queued, 1), (Retried::Settled, 1)].into();
    assert_eq!(jobs.retry_items(run, None).await.unwrap(), Some(came_of));
    assert_eq!(marked().await, [true, false]);
    running.stop().await;
}

#[tokio::test]
async fn the_databases_statistics_are_gathered_and_a_run_that_finds_none_to_gather_isnt_kept() {
    let s = setup().await;
    let jobs = Jobs::builder(s.context.clone(), s.db.clone())
        .handler(jobs::statistics::handler())
        .cpu(CpuPool::new(1))
        .build();
    let running = Running::start(&jobs);
    // The queue's own tables have rows: they need statistics.
    jobs.queue(jobs::statistics::STATISTICS, "", Class::Upkeep, false).await.unwrap();
    until("the first run is kept", async || !all_runs(&jobs).await.is_empty()).await;
    let run = all_runs(&jobs).await.remove(0);
    assert_eq!(run.outcome, Outcome::Finished);
    assert!(run.done > 0, "{run:?}");
    assert!(run.summary.as_deref().is_some_and(|s| s.starts_with("Updated the statistics of ")), "{run:?}");
    // How many, and no names: they're the log's.
    assert!(run.summary.as_deref().is_some_and(|s| s.ends_with(" tables") && !s.contains(':')), "{run:?}");
    let measured: i64 = sqlx::query_scalar("SELECT count(*) FROM sqlite_stat1").fetch_one(s.db.read()).await.unwrap();
    assert!(measured > 0);

    // The first run's own record is a table's first row: measured, so that
    // nothing has grown since. Then a run only checks, and isn't kept.
    s.db.gather_statistics().await.unwrap();
    let at = s.now();
    jobs.queue(jobs::statistics::STATISTICS, "", Class::Upkeep, false).await.unwrap();
    until("checked", async || {
        jobs.kind_summaries().await.unwrap().iter().any(|k| k.last_checked.is_some_and(|c| c >= at))
    })
    .await;
    assert_eq!(all_runs(&jobs).await.len(), 1);
    running.stop().await;
}

#[test]
fn the_databases_statistics_are_an_hourly_check() {
    let schedule = jobs::statistics::schedule();
    assert_eq!((schedule.kind, schedule.class, schedule.check), (jobs::statistics::STATISTICS, Class::Upkeep, true));
    assert_eq!(schedule.every, Duration::from_secs(3600));
}
