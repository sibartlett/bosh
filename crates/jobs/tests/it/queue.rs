//! The queue with a database and handlers, as the server's parts use it.

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use context::{Context, ManualClock, SeededRandom};
use jobs::{ATTEMPTS, BoxFuture, Claim, Class, CpuPool, Done, Handler, JobCx, JobError, Jobs, Schedule};

/// A handler that does what each subject's script says, and records it.
#[derive(Default)]
struct Scripted {
    log: Mutex<Vec<String>>,
    /// Subjects that fail, retryably.
    failing: Mutex<Vec<String>>,
    /// Subjects that wait until they're taken off this list (or asked to
    /// stop). A list checked every turn, not a `Notify`: a notification
    /// sent between two turns would reach no one, and the job would hold
    /// for ever.
    holding: Mutex<Vec<String>>,
    gave_up: Mutex<Vec<String>>,
    /// Subjects whose next give-up fails, once each.
    unrecorded: Mutex<std::collections::HashSet<String>>,
    checkpoints: Mutex<HashMap<String, Option<Vec<u8>>>>,
}

impl Scripted {
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

impl Handler for Scripted {
    fn kind(&self) -> &'static str {
        "test.step"
    }

    fn claims(&self, subject: &str) -> Vec<Claim> {
        // "a1" holds disk a; "b1" disk b; others nothing.
        match subject.chars().next() {
            Some(d @ ('a' | 'b')) => vec![Claim::new(format!("disk:{d}"), 1)],
            _ => Vec::new(),
        }
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        #[allow(clippy::panic, reason = "the test is of a panic before the future")]
        if job.subject.starts_with("a-panics") {
            panic!("before the future");
        }
        Box::pin(async move {
            self.checkpoints.lock().unwrap().insert(job.subject.clone(), job.checkpoint.clone());
            self.log.lock().unwrap().push(format!("start {}", job.subject));
            while self.holding.lock().unwrap().contains(&job.subject) {
                tokio::time::sleep(Duration::from_millis(10)).await;
                if job.should_stop() {
                    job.checkpoint(b"halfway").await?;
                    self.log.lock().unwrap().push(format!("stopped {}", job.subject));
                    return Ok(Done::Stopped);
                }
            }
            if job.subject.starts_with("fatal") {
                return Err(JobError::give_up("it isn't media"));
            }
            if job.subject.starts_with("marks") {
                job.checkpoint(b"mark").await?;
            }
            if self.failing.lock().unwrap().contains(&job.subject) {
                return Err(JobError::retry("the provider is down"));
            }
            self.log.lock().unwrap().push(format!("done {}", job.subject));
            if let Some(next) = job.subject.strip_prefix("then-") {
                job.queue("test.step", next, Class::New).await.map_err(|err| JobError::retry(err.to_string()))?;
            }
            if job.subject.starts_with("later") {
                job.checkpoint(b"mark").await?;
                return Ok(Done::After(Duration::from_secs(60)));
            }
            if job.subject.starts_with("yields") {
                return Ok(Done::GaveWay(Duration::from_secs(60)));
            }
            if job.subject.starts_with("waits") {
                job.checkpoint(b"mark").await?;
                job.waiting_for("disk_space");
                return Ok(Done::HeldInClass(Duration::from_secs(60)));
            }
            if job.subject.starts_with("keep") {
                job.checkpoint(b"mark").await?;
                return Ok(Done::Held(Duration::from_secs(60)));
            }
            Ok(Done::Finished)
        })
    }

    fn gave_up<'a>(&'a self, subject: &'a str, _: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.gave_up.lock().unwrap().push(subject.to_owned());
            if self.unrecorded.lock().unwrap().remove(subject) {
                return Err("its subject can't be written".to_owned());
            }
            Ok(())
        })
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    context: Context,
    handler: Arc<Scripted>,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(5)));
    Setup { _dir: dir, db, clock, context, handler: Arc::new(Scripted::default()) }
}

impl Setup {
    fn jobs(&self) -> Jobs {
        self.builder().build()
    }

    fn builder(&self) -> jobs::Builder {
        Jobs::builder(self.context.clone(), self.db.clone()).handler(self.handler.clone()).cpu(CpuPool::new(1))
    }
}

/// Runs the queue in the background; stopped when dropped.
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

/// Waits (5 s at most) until `done` holds.
async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..500 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting until {what}");
}

#[tokio::test]
async fn a_job_is_queued_once_and_raised_not_doubled() {
    let s = setup().await;
    let jobs = s.jobs();
    jobs.pause("test.step", None).await.unwrap();
    jobs.queue("test.step", "x", Class::Idle, false).await.unwrap();
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    jobs.queue("test.step", "x", Class::Upkeep, true).await.unwrap();
    let list = jobs.list(10).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!((list[0].class, list[0].soon), (Class::New, true), "raised to the highest class asked, never lowered");
}

#[tokio::test]
async fn jobs_run_by_class_one_at_a_time_per_disk() {
    let s = setup().await;
    let jobs = s.jobs();
    jobs.pause("test.step", None).await.unwrap();
    jobs.queue("test.step", "a-idle", Class::Idle, false).await.unwrap();
    jobs.queue("test.step", "a-new", Class::New, false).await.unwrap();
    jobs.queue("test.step", "a-wait", Class::Waiting, false).await.unwrap();
    jobs.quiet_hours(true);
    jobs.resume("test.step").await.unwrap();
    let running = Running::start(&jobs);
    until("all ran", async || s.handler.log().len() == 6).await;
    let log = s.handler.log();
    assert_eq!(
        log,
        ["start a-wait", "done a-wait", "start a-new", "done a-new", "start a-idle", "done a-idle"],
        "one at a time on disk a, best class first"
    );
    // The handler logs before the queue records the end.
    until("finished jobs go", async || jobs.list(10).await.unwrap().is_empty()).await;
    running.stop().await;
}

#[tokio::test]
async fn a_job_queued_while_it_runs_runs_again() {
    let s = setup().await;
    s.handler.holding.lock().unwrap().push("x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    until("x started", async || s.handler.log().contains(&"start x".to_owned())).await;
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    s.handler.holding.lock().unwrap().clear();
    until("x ran twice", async || s.handler.log().iter().filter(|l| *l == "done x").count() == 2).await;
    running.stop().await;
}

#[tokio::test]
async fn a_job_queues_what_it_leaves_to_another() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "then-next", Class::Waiting, true).await.unwrap();
    until("what it queued ran", async || s.handler.log().len() == 4).await;
    assert_eq!(s.handler.log(), ["start then-next", "done then-next", "start next", "done next"]);
    running.stop().await;
}

#[tokio::test]
async fn a_job_done_for_now_runs_again_after_its_wait() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "later", Class::New, false).await.unwrap();
    until("it ran, and waits", async || {
        s.handler.log().len() == 2 && jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)
    })
    .await;
    assert_eq!(s.handler.log(), ["start later", "done later"]);
    let job = jobs.list(1).await.unwrap().remove(0);
    assert_eq!((job.attempts, job.last_error), (0, None), "not a failure");
    assert_eq!(job.class, Class::Upkeep, "no one waits for it now");

    s.clock.advance(Duration::from_secs(59));
    jobs.wake();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.handler.log().len(), 2, "not before its wait");
    s.clock.advance(Duration::from_secs(1));
    jobs.wake();
    until("it ran again", async || s.handler.log().len() == 4).await;
    running.stop().await;
}

#[tokio::test]
async fn a_job_asked_for_again_runs_without_its_wait() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "later", Class::Waiting, true).await.unwrap();
    until("it ran, and waits", async || {
        s.handler.log().len() == 2 && jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)
    })
    .await;
    jobs.queue("test.step", "later", Class::Waiting, true).await.unwrap();
    until("it ran again, at once", async || s.handler.log().len() == 4).await;
    running.stop().await;
}

#[tokio::test]
async fn a_failing_job_waits_longer_each_time_then_is_given_up_on() {
    let s = setup().await;
    s.handler.failing.lock().unwrap().push("x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    until("the first failure is recorded", async || {
        jobs.list(1).await.unwrap().first().is_some_and(|j| j.attempts == 1)
    })
    .await;
    let job = jobs.list(1).await.unwrap().remove(0);
    assert_eq!(job.last_error.as_deref(), Some("the provider is down"));
    assert!(!job.running);

    // Each delay passes on the clock; the queue is told to look.
    for attempt in 2..=ATTEMPTS {
        s.clock.advance(jobs::retry_delay(attempt - 1));
        jobs.wake();
        if attempt < ATTEMPTS {
            until("the next failure", async || {
                jobs.list(1).await.unwrap().first().is_some_and(|j| j.attempts == attempt)
            })
            .await;
        }
    }
    until("given up", async || !s.handler.gave_up.lock().unwrap().is_empty()).await;
    assert_eq!(*s.handler.gave_up.lock().unwrap(), ["x"]);
    until("dropped from the queue", async || jobs.list(10).await.unwrap().is_empty()).await;
    running.stop().await;
}

#[tokio::test]
async fn a_better_job_stops_a_worse_one_at_its_checkpoint() {
    let s = setup().await;
    s.handler.holding.lock().unwrap().push("a-long".into());
    let jobs = s.jobs();
    jobs.quiet_hours(true);
    let running = Running::start(&jobs);
    jobs.queue("test.step", "a-long", Class::Idle, false).await.unwrap();
    until("the long job started", async || s.handler.log().contains(&"start a-long".to_owned())).await;
    jobs.queue("test.step", "a-now", Class::Waiting, false).await.unwrap();
    until("the waiting job ran", async || s.handler.log().contains(&"done a-now".to_owned())).await;
    let log = s.handler.log();
    let stopped = log.iter().position(|l| l == "stopped a-long").unwrap();
    let started = log.iter().position(|l| l == "start a-now").unwrap();
    assert!(stopped < started, "{log:?}");

    // The long job goes on afterwards, from its checkpoint.
    until("the long job went on", async || log_count(&s, "start a-long") == 2).await;
    assert_eq!(s.handler.checkpoints.lock().unwrap()["a-long"].as_deref(), Some(&b"halfway"[..]));
    running.stop().await;
}

/// Waits until the one job there is has run `runs` times, and waits.
async fn waits_after(s: &Setup, jobs: &Jobs, runs: usize) -> jobs::JobInfo {
    until("it ran, and waits", async || {
        s.handler.log().iter().filter(|line| line.starts_with("start")).count() == runs
            && jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)
    })
    .await;
    jobs.list(1).await.unwrap().remove(0)
}

/// The run after its failure is the one it was queued again for: its tries
/// aren't counted afresh once they're used up.
#[tokio::test]
async fn a_job_queued_again_while_it_runs_and_fails_is_tried_no_more_often() {
    let s = setup().await;
    s.handler.failing.lock().unwrap().push("marks".into());
    s.handler.holding.lock().unwrap().push("marks".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "marks", Class::New, false).await.unwrap();
    until("it started", async || log_count(&s, "start marks") == 1).await;
    jobs.queue("test.step", "marks", Class::New, false).await.unwrap();
    s.handler.holding.lock().unwrap().clear();
    for attempt in 1..ATTEMPTS {
        let job = waits_after(&s, &jobs, usize::try_from(attempt).unwrap()).await;
        assert_eq!(job.attempts, attempt);
        let checkpoint = s.handler.checkpoints.lock().unwrap()["marks"].clone();
        if attempt == 2 {
            assert_eq!(checkpoint, None, "it starts again: it was queued after what it had done");
        } else if attempt > 2 {
            assert_eq!(checkpoint.as_deref(), Some(&b"mark"[..]));
        }
        s.clock.advance(jobs::retry_delay(attempt));
        jobs.wake();
    }
    until("given up", async || jobs.list(1).await.unwrap().is_empty()).await;
    assert_eq!(*s.handler.gave_up.lock().unwrap(), ["marks"]);
    assert_eq!(log_count(&s, "start marks"), usize::try_from(ATTEMPTS).unwrap());
    running.stop().await;
}

/// Giving way in between doesn't start a failing job's tries again; waiting for
/// what it needs does. It waits for that meanwhile, not a failure's delay.
#[tokio::test]
async fn a_job_that_gives_way_between_failures_keeps_its_count_of_them() {
    for (subject, counted) in [("yields", 1), ("waits", 0)] {
        let s = setup().await;
        let fails = |fails: bool| {
            let mut failing = s.handler.failing.lock().unwrap();
            failing.clear();
            failing.extend(fails.then(|| subject.to_owned()));
        };
        fails(true);
        let jobs = s.jobs();
        let running = Running::start(&jobs);
        jobs.queue("test.step", subject, Class::New, false).await.unwrap();
        assert_eq!(waits_after(&s, &jobs, 1).await.attempts, 1);
        assert_eq!(jobs.failing("test.step", &[subject.to_owned()]).await.unwrap(), [subject]);

        fails(false);
        s.clock.advance(jobs::retry_delay(1));
        jobs.wake();
        let job = waits_after(&s, &jobs, 2).await;
        assert_eq!((job.attempts, job.last_error), (counted, None), "{subject}");
        // It isn't waiting out a failure: it's let go when what it waits for
        // is over.
        assert!(jobs.failing("test.step", &[subject.to_owned()]).await.unwrap().is_empty(), "{subject}");
        let overview = jobs.overview(9).await.unwrap();
        assert_eq!((overview.retrying_total, overview.waiting.len()), (0, 1), "{subject}");
        assert_eq!(jobs.of_kind("test.step", None, 9).await.unwrap().1, 1, "{subject}");
        fails(true);
        assert_eq!(jobs.hurry("test.step", None).await.unwrap(), 1, "{subject}");
        assert_eq!(waits_after(&s, &jobs, 3).await.attempts, counted + 1, "{subject}");
        running.stop().await;
    }
}

fn log_count(s: &Setup, line: &str) -> usize {
    s.handler.log().iter().filter(|l| *l == line).count()
}

#[tokio::test]
async fn idle_work_waits_for_playback_to_end_and_a_minute_more() {
    let s = setup().await;
    let jobs = s.jobs();
    jobs.quiet_hours(true);
    jobs.playing(true);
    let running = Running::start(&jobs);
    jobs.queue("test.step", "idle", Class::Idle, false).await.unwrap();
    jobs.queue("test.step", "upkeep", Class::Upkeep, false).await.unwrap();
    until("upkeep ran", async || s.handler.log().contains(&"done upkeep".to_owned())).await;
    jobs.playing(false);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!s.handler.log().contains(&"start idle".to_owned()), "not within a minute of playback");
    s.clock.advance(jobs::AFTER_PLAYING);
    jobs.wake();
    until("idle ran", async || s.handler.log().contains(&"done idle".to_owned())).await;
    running.stop().await;
}

#[tokio::test]
async fn jobs_that_wait_too_long_move_up() {
    let s = setup().await;
    let jobs = s.jobs();
    jobs.pause("test.step", None).await.unwrap();
    jobs.queue("test.step", "u", Class::Upkeep, false).await.unwrap();
    let running = Running::start(&jobs);
    s.clock.advance(jobs::UPKEEP_WAITS_AT_MOST + Duration::from_secs(61));
    jobs.wake();
    until("upkeep moved to new", async || jobs.list(1).await.unwrap()[0].class == Class::New).await;
    s.clock.advance(jobs::NEW_WAITS_AT_MOST + Duration::from_secs(61));
    jobs.wake();
    until("new moved to live", async || jobs.list(1).await.unwrap()[0].class == Class::Live).await;
    running.stop().await;
}

#[tokio::test]
async fn a_restart_goes_on_from_the_checkpoint() {
    let s = setup().await;
    s.handler.holding.lock().unwrap().push("x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    until("x started", async || s.handler.log().contains(&"start x".to_owned())).await;
    // A stop asks it to stop at its checkpoint.
    running.stop().await;
    assert!(s.handler.log().contains(&"stopped x".to_owned()));
    s.handler.holding.lock().unwrap().clear();

    let again = s.jobs();
    let running = Running::start(&again);
    until("x finished", async || s.handler.log().contains(&"done x".to_owned())).await;
    assert_eq!(s.handler.checkpoints.lock().unwrap()["x"].as_deref(), Some(&b"halfway"[..]));
    running.stop().await;
}

#[tokio::test]
async fn cancelling_and_running_now() {
    let s = setup().await;
    let jobs = s.jobs();
    jobs.pause("test.step", None).await.unwrap();
    jobs.queue("test.step", "gone", Class::Idle, false).await.unwrap();
    jobs.queue("test.step", "now", Class::Idle, false).await.unwrap();
    let list = jobs.list(10).await.unwrap();
    let gone = list.iter().find(|j| j.subject == "gone").unwrap().id;
    let now = list.iter().find(|j| j.subject == "now").unwrap().id;
    assert!(jobs.cancel(gone).await.unwrap());
    assert!(jobs.run_now(now).await.unwrap());
    let list = jobs.list(10).await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].class, Class::Waiting);
    assert_eq!(jobs.paused().await.unwrap(), ["test.step"]);
}

#[tokio::test]
async fn a_schedule_missed_while_off_runs_a_minute_after_start() {
    let s = setup().await;
    let schedule = Schedule {
        name: "nightly".into(),
        every: Duration::from_secs(86_400),
        kind: "test.step",
        subject: "scheduled".into(),
        class: Class::Upkeep,
        check: false,
    };
    let jobs = s.builder().schedule(schedule).build();
    let running = Running::start(&jobs);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(s.handler.log().is_empty(), "not at start");
    s.clock.advance(jobs::MISSED_RUN_DELAY);
    jobs.wake();
    until("the scheduled job ran", async || s.handler.log().contains(&"done scheduled".to_owned())).await;
    running.stop().await;
}

#[tokio::test]
async fn the_processor_pool_is_a_resource_the_size_of_the_pool() {
    let s = setup().await;
    let jobs = s.builder().cpu(CpuPool::new(3)).build();
    assert_eq!(jobs.cpu().threads(), 3);
    assert_eq!(jobs.cpu().run(|| 6 * 7).await.unwrap(), 42);
}

#[tokio::test]
async fn a_handler_that_panics_frees_what_it_held_and_tries_again() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "a-panics", Class::New, false).await.unwrap();
    until("the panic is a failure", async || jobs.list(1).await.unwrap().first().is_some_and(|j| j.attempts == 1))
        .await;
    assert_eq!(jobs.list(1).await.unwrap()[0].last_error.as_deref(), Some("the job panicked"));
    jobs.queue("test.step", "a-after", Class::New, false).await.unwrap();
    until("disk a is free again", async || s.handler.log().contains(&"done a-after".to_owned())).await;
    running.stop().await;
}

#[tokio::test]
async fn jobs_no_handler_knows_dont_hold_up_the_rest() {
    let s = setup().await;
    let jobs = s.jobs();
    for n in 0..700 {
        jobs.queue("gone.kind", &n.to_string(), Class::Waiting, false).await.unwrap();
    }
    jobs.queue("test.step", "known", Class::Idle, false).await.unwrap();
    let running = Running::start(&jobs);
    until("the known job ran", async || s.handler.log().contains(&"done known".to_owned())).await;
    running.stop().await;
}

#[tokio::test]
async fn a_backlog_on_one_disk_doesnt_hide_work_for_another() {
    let s = setup().await;
    s.handler.holding.lock().unwrap().push("a-0".into());
    let jobs = s.jobs();
    jobs.pause("test.step", None).await.unwrap();
    for n in 0..700 {
        jobs.queue("test.step", &format!("a-{n}"), Class::New, false).await.unwrap();
    }
    jobs.queue("test.step", "b-late", Class::New, false).await.unwrap();
    jobs.resume("test.step").await.unwrap();
    let running = Running::start(&jobs);
    until("disk b's job ran", async || s.handler.log().contains(&"done b-late".to_owned())).await;
    running.stop().await;
}

#[tokio::test]
async fn queued_again_while_it_ran_survives_being_given_up_on() {
    let s = setup().await;
    s.handler.holding.lock().unwrap().push("fatal-x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "fatal-x", Class::New, false).await.unwrap();
    until("it started", async || s.handler.log().contains(&"start fatal-x".to_owned())).await;
    // The file changed while it ran: queued again.
    jobs.queue("test.step", "fatal-x", Class::New, false).await.unwrap();
    s.handler.holding.lock().unwrap().clear();
    until("it ran again", async || s.handler.log().iter().filter(|l| *l == "start fatal-x").count() == 2).await;
    until("then it went", async || jobs.list(10).await.unwrap().is_empty()).await;
    // Only the run after was given up on: the first, queued again, wasn't.
    assert_eq!(*s.handler.gave_up.lock().unwrap(), ["fatal-x"]);
    let mut outcomes: Vec<jobs::Outcome> =
        jobs.runs(&jobs::RunFilter::default(), 10).await.unwrap().iter().map(|r| r.outcome).collect();
    outcomes.reverse();
    assert_eq!(outcomes, [jobs::Outcome::Failed, jobs::Outcome::GaveUp]);
    running.stop().await;
}

#[tokio::test]
async fn a_give_up_that_fails_is_tried_again_without_running_the_job() {
    let s = setup().await;
    s.handler.unrecorded.lock().unwrap().insert("fatal-x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "fatal-x", Class::New, false).await.unwrap();
    until("its give-up failed", async || {
        !s.handler.gave_up.lock().unwrap().is_empty() && jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)
    })
    .await;
    let job = jobs.list(1).await.unwrap().remove(0);
    assert_eq!(job.last_error.as_deref(), Some("it isn't media"), "the job's error, kept to give up with");
    assert_eq!(job.attempts, 1);
    assert!(jobs.queued("test.step", &["fatal-x".to_owned()]).await.unwrap().is_empty(), "it won't run again");

    s.clock.advance(jobs::RETRY_FIRST);
    jobs.wake();
    until("given up on again", async || s.handler.gave_up.lock().unwrap().len() == 2).await;
    until("then it went", async || jobs.list(10).await.unwrap().is_empty()).await;
    assert_eq!(s.handler.log(), ["start fatal-x"], "the job didn't run again");
    running.stop().await;
}

#[tokio::test]
async fn a_job_waiting_to_give_up_runs_again_when_queued_again() {
    let s = setup().await;
    s.handler.unrecorded.lock().unwrap().insert("fatal-x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "fatal-x", Class::New, false).await.unwrap();
    until("its give-up failed", async || {
        !s.handler.gave_up.lock().unwrap().is_empty() && jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)
    })
    .await;

    // Queued again before the give-up is tried again: it runs, as new.
    jobs.queue("test.step", "fatal-x", Class::New, false).await.unwrap();
    until("it ran again", async || s.handler.log().len() == 2).await;
    until("given up on, recorded this time", async || jobs.list(10).await.unwrap().is_empty()).await;
    assert_eq!(s.handler.gave_up.lock().unwrap().len(), 2);
    running.stop().await;
}

#[tokio::test]
async fn which_jobs_are_due_to_run() {
    let s = setup().await;
    s.handler.holding.lock().unwrap().extend(["held".to_owned(), "held-again".to_owned()]);
    let jobs = s.jobs();
    let subjects: Vec<String> = ["later", "held", "held-again", "waiting", "never"].map(str::to_owned).into();
    let due = async || jobs.due("test.step", &subjects).await.unwrap();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "later", Class::Waiting, true).await.unwrap();
    jobs.queue("test.step", "held", Class::Waiting, true).await.unwrap();
    jobs.queue("test.step", "held-again", Class::Waiting, true).await.unwrap();
    until("they ran", async || {
        let log = s.handler.log();
        ["done later", "start held", "start held-again"].iter().all(|line| log.contains(&(*line).to_owned()))
            && jobs.list(5).await.unwrap().iter().any(|j| j.subject == "later" && !j.running)
    })
    .await;
    // Done for now, waiting its time; and two running.
    assert_eq!(due().await, ["held", "held-again"]);
    running.stop().await;

    // Queued, while the queue doesn't run, and another kind's.
    let jobs = s.jobs();
    jobs.queue("test.step", "waiting", Class::New, false).await.unwrap();
    jobs.queue("other.step", "never", Class::New, false).await.unwrap();
    let due = jobs.due("test.step", &subjects).await.unwrap();
    assert!(due.contains(&"waiting".to_owned()) && !due.contains(&"never".to_owned()), "{due:?}");
    // Its wait over.
    s.clock.advance(Duration::from_secs(60));
    assert!(jobs.due("test.step", &subjects).await.unwrap().contains(&"later".to_owned()));
}

#[tokio::test]
async fn a_job_held_in_its_class_keeps_its_class_and_checkpoint_and_waits() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "waits", Class::Waiting, false).await.unwrap();
    until("it ran, and waits", async || {
        s.handler.log().len() == 2 && jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)
    })
    .await;
    let job = jobs.list(1).await.unwrap().remove(0);
    assert_eq!((job.class, job.attempts), (Class::Waiting, 0), "someone still waits for it");
    assert!(job.not_before > 0, "it waits");
    s.clock.advance(Duration::from_secs(60));
    jobs.wake();
    until("it ran again", async || s.handler.log().len() == 4).await;
    assert_eq!(s.handler.checkpoints.lock().unwrap()["waits"].as_deref(), Some(&b"mark"[..]), "from its checkpoint");
    running.stop().await;
}

#[tokio::test]
async fn a_hold_ends_when_the_job_is_hurried_or_queued_again_at_once() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    let held = async |subject: &str| -> bool {
        sqlx::query_scalar::<_, i64>("SELECT held FROM jobs WHERE subject = ?1")
            .bind(subject)
            .fetch_one(s.db.read())
            .await
            .unwrap()
            != 0
    };
    jobs.queue("test.step", "waits-a", Class::Waiting, false).await.unwrap();
    jobs.queue("test.step", "waits-b", Class::Waiting, false).await.unwrap();
    until("both ran, and wait", async || held("waits-a").await && held("waits-b").await).await;
    running.stop().await;
    jobs.queue("test.step", "waits-a", Class::Upkeep, false).await.unwrap();
    assert!(held("waits-a").await, "queued again to wait as it does: still held");
    jobs.queue("test.step", "waits-a", Class::Waiting, false).await.unwrap();
    assert!(!held("waits-a").await, "queued again to run at once");
    jobs.hurry("test.step", Some("waits-b")).await.unwrap();
    assert!(!held("waits-b").await, "hurried");
}

#[tokio::test]
async fn a_job_that_gives_way_keeps_its_class_and_waits() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "yields", Class::New, false).await.unwrap();
    until("it ran, and waits", async || {
        s.handler.log().len() == 2 && jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)
    })
    .await;
    let job = jobs.list(1).await.unwrap().remove(0);
    assert_eq!((job.class, job.attempts), (Class::New, 0), "what it was queued for still waits");
    s.clock.advance(Duration::from_secs(59));
    jobs.wake();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(s.handler.log().len(), 2, "not before its wait");
    s.clock.advance(Duration::from_secs(1));
    jobs.wake();
    until("it ran again", async || s.handler.log().len() == 4).await;
    running.stop().await;
}

#[tokio::test]
async fn which_jobs_wait_their_turn_and_which_are_failing() {
    let s = setup().await;
    // `lib/title` too, or it could run and be gone before it's counted.
    s.handler.holding.lock().unwrap().extend(["a-held".to_owned(), "lib/title".to_owned()]);
    s.handler.failing.lock().unwrap().push("down".to_owned());
    let jobs = s.jobs();
    let subjects: Vec<String> = ["a-held", "down", "a-new", "a-upkeep"].map(str::to_owned).into();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "a-held", Class::Waiting, true).await.unwrap();
    jobs.queue("test.step", "down", Class::Waiting, true).await.unwrap();
    until("one runs and one failed", async || {
        jobs.list(5).await.unwrap().iter().any(|j| j.subject == "down" && j.attempts > 0 && !j.running)
            && s.handler.log().contains(&"start a-held".to_owned())
    })
    .await;
    // These wait for the disk the one running holds.
    jobs.queue("test.step", "a-new", Class::New, false).await.unwrap();
    jobs.queue("test.step", "a-upkeep", Class::Upkeep, false).await.unwrap();
    // Not the one running, nor one waiting out its failure, nor a worse class.
    assert_eq!(jobs.waiting("test.step", &subjects, Class::New).await.unwrap(), ["a-new"]);
    assert_eq!(jobs.waiting("test.step", &subjects, Class::Upkeep).await.unwrap(), ["a-new", "a-upkeep"]);
    // Failing, though its wait isn't over.
    assert_eq!(jobs.failing("test.step", &subjects).await.unwrap(), ["down"]);
    // One of a part of a subject counts for the subject, not for another
    // whose name only starts the same.
    let wholes = ["lib", "li", "lib/title", ""].map(str::to_owned);
    assert!(jobs.parts_queued("test.step", &wholes).await.unwrap().is_empty());
    jobs.queue("test.step", "lib/title", Class::Waiting, true).await.unwrap();
    assert_eq!(jobs.parts_queued("test.step", &wholes).await.unwrap(), ["lib"]);
    jobs.pause("test.step", None).await.unwrap();
    assert!(jobs.waiting("test.step", &subjects, Class::Upkeep).await.unwrap().is_empty(), "paused");
    s.handler.holding.lock().unwrap().clear();
    running.stop().await;
}

#[tokio::test]
async fn jobs_of_a_kind_waiting_for_later_are_hurried() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "later", Class::New, false).await.unwrap();
    until("it ran, and waits", async || {
        s.handler.log().len() == 2 && jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)
    })
    .await;
    assert_eq!(jobs.hurry("test.other", None).await.unwrap(), 0, "only its own kind");
    assert_eq!(jobs.hurry("test.step", Some("other")).await.unwrap(), 0, "only its own subject");
    assert_eq!(jobs.hurry("test.step", Some("later")).await.unwrap(), 1);
    until("it ran again, before its wait", async || s.handler.log().len() == 4).await;
    let job = jobs.list(1).await.unwrap().remove(0);
    assert_eq!(job.class, Class::Upkeep, "its class stays");
    running.stop().await;
}

#[tokio::test]
async fn a_job_hurried_while_it_runs_doesnt_wait_out_the_wait_it_ends_with() {
    let s = setup().await;
    s.handler.holding.lock().unwrap().push("later".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "later", Class::New, false).await.unwrap();
    until("it started", async || s.handler.log().contains(&"start later".to_owned())).await;
    // What it waits for came while it ran, perhaps after it looked.
    assert_eq!(jobs.hurry("test.step", None).await.unwrap(), 0, "none was waiting");
    s.handler.holding.lock().unwrap().clear();
    until("it ran again, before its wait", async || {
        s.handler.log().iter().filter(|line| *line == "done later").count() == 2
    })
    .await;
    // Hurried once: the second run's wait holds.
    until("it waits", async || jobs.list(1).await.unwrap().first().is_some_and(|j| !j.running)).await;
    let job = jobs.list(1).await.unwrap().remove(0);
    assert!(job.not_before > 0, "{job:?}");
    running.stop().await;
}

#[tokio::test]
async fn a_job_hurried_while_it_runs_and_finishes_isnt_run_again() {
    let s = setup().await;
    s.handler.holding.lock().unwrap().push("x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    until("it started", async || s.handler.log().contains(&"start x".to_owned())).await;
    jobs.hurry("test.step", None).await.unwrap();
    s.handler.holding.lock().unwrap().clear();
    until("it went", async || jobs.list(1).await.unwrap().is_empty()).await;
    assert_eq!(s.handler.log(), ["start x", "done x"]);
    running.stop().await;
}

#[tokio::test]
async fn a_held_job_goes_on_from_its_checkpoint_and_one_done_for_now_doesnt() {
    let s = setup().await;
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "keep", Class::New, false).await.unwrap();
    jobs.queue("test.step", "later", Class::New, false).await.unwrap();
    until("both ran, and wait", async || {
        let log = s.handler.log();
        log.contains(&"done keep".to_owned())
            && log.contains(&"done later".to_owned())
            && jobs.list(2).await.unwrap().iter().all(|j| !j.running)
    })
    .await;
    let waiting = jobs.list(2).await.unwrap();
    assert!(waiting.iter().all(|j| j.class == Class::Upkeep && j.not_before > 0), "{waiting:?}");
    assert_eq!(jobs.hurry("test.step", None).await.unwrap(), 2);
    until("both ran again", async || s.handler.log().len() == 8).await;
    let checkpoints = s.handler.checkpoints.lock().unwrap().clone();
    assert_eq!(checkpoints.get("keep"), Some(&Some(b"mark".to_vec())), "held: it goes on");
    assert_eq!(checkpoints.get("later"), Some(&None), "done for now: it starts again");
    running.stop().await;
}

#[tokio::test]
async fn a_job_waiting_out_a_failure_isnt_hurried() {
    let s = setup().await;
    s.handler.failing.lock().unwrap().push("x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    until("the first failure is recorded", async || {
        jobs.list(1).await.unwrap().first().is_some_and(|j| j.attempts == 1 && !j.running)
    })
    .await;
    assert_eq!(jobs.hurry("test.step", None).await.unwrap(), 0);
    running.stop().await;
}

#[tokio::test]
async fn a_pause_holds_across_a_restart_and_says_who_paused() {
    let s = setup().await;
    let simon = uuid::Uuid::from_u128(7);
    let jobs = s.jobs();
    jobs.pause("test.step", Some(simon)).await.unwrap();
    // Paused again by someone else: who and when stay the first's.
    s.clock.advance(Duration::from_secs(60));
    jobs.pause("test.step", Some(uuid::Uuid::from_u128(8))).await.unwrap();
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    drop(jobs);

    // The server starts again: a new queue on the same database.
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    let paused = jobs.paused_kinds().await.unwrap();
    assert_eq!(paused.len(), 1);
    assert_eq!(paused[0].kind, "test.step");
    assert_eq!(paused[0].by, Some(simon));
    assert_eq!(paused[0].since, 1_795_000_000_000);
    let overview = jobs.overview(10).await.unwrap();
    assert_eq!(overview.waiting.len(), 1);
    assert_eq!(overview.waiting[0].why, jobs::Why::Paused);
    assert_eq!(overview.waiting[0].count, 1);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(s.handler.log().is_empty(), "a paused kind's jobs wait after the restart");

    jobs.resume("test.step").await.unwrap();
    until("the job runs once resumed", async || s.handler.log().contains(&"done x".to_owned())).await;
    assert!(jobs.paused_kinds().await.unwrap().is_empty());
    running.stop().await;
}

#[tokio::test]
async fn the_overview_says_what_waits_and_why() {
    let s = setup().await;
    let jobs = s.jobs();
    jobs.queue("test.step", "a1", Class::New, false).await.unwrap();
    jobs.queue("test.step", "b1", Class::Idle, false).await.unwrap();
    jobs.queue("other.kind", "x", Class::Upkeep, false).await.unwrap();
    jobs.playing(true);
    let overview = jobs.overview(10).await.unwrap();
    let why: Vec<_> = overview.waiting.iter().map(|k| (k.class, k.kind.as_str(), k.why.clone())).collect();
    assert_eq!(
        why,
        [
            (Class::New, "test.step", jobs::Why::Ready),
            (Class::Upkeep, "other.kind", jobs::Why::NotRun),
            (Class::Idle, "test.step", jobs::Why::Playback),
        ]
    );
    let (listed, total) = jobs.of_kind("test.step", None, 1).await.unwrap();
    assert_eq!(total, 2);
    assert_eq!(listed[0].subject, "a1", "in the order they'll run");
}

#[tokio::test]
async fn a_paused_kind_whose_jobs_wait_out_failures_still_shows_to_be_resumed() {
    let s = setup().await;
    s.handler.failing.lock().unwrap().push("x".into());
    let jobs = s.jobs();
    let running = Running::start(&jobs);
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    until("the first failure is recorded", async || {
        jobs.list(1).await.unwrap().first().is_some_and(|j| j.attempts == 1 && !j.running)
    })
    .await;
    running.stop().await;
    assert!(jobs.overview(10).await.unwrap().waiting.is_empty(), "waiting out a failure, not in line");
    jobs.pause("test.step", None).await.unwrap();
    let overview = jobs.overview(10).await.unwrap();
    let why: Vec<_> = overview.waiting.iter().map(|k| (k.kind.as_str(), k.count, k.why.clone())).collect();
    assert_eq!(why, [("test.step", 1, jobs::Why::Paused)], "its row is where it's resumed");
    assert_eq!(overview.retrying_total, 0, "counted once, with its row");
    assert_eq!(jobs.of_kind("test.step", None, 5).await.unwrap().1, 1, "and listed under it");
}

#[tokio::test]
async fn changes_to_the_queue_are_told_once_written() {
    let s = setup().await;
    let jobs = s.jobs();
    let mut changes = jobs.changes("test.step");
    // Of another kind: not told.
    jobs.queue("test.other", "z", Class::New, false).await.unwrap();
    assert!(jobs.cancel(jobs.list(10).await.unwrap()[0].id).await.unwrap());
    let change = |subject: &str| jobs::QueueChange { kind: "test.step".into(), subject: subject.into() };
    let next = async |changes: &mut tokio::sync::mpsc::UnboundedReceiver<jobs::QueueChange>| {
        tokio::time::timeout(Duration::from_secs(5), changes.recv()).await.unwrap().unwrap()
    };
    jobs.queue("test.step", "x", Class::New, false).await.unwrap();
    assert_eq!(next(&mut changes).await, change("x"), "queued");
    let running = Running::start(&jobs);
    assert_eq!(next(&mut changes).await, change("x"), "finished");
    assert!(jobs.list(10).await.unwrap().is_empty(), "told once it's out of the queue");

    // Cancelled, and let run sooner.
    jobs.pause("test.step", None).await.unwrap();
    jobs.queue("test.step", "y", Class::Idle, false).await.unwrap();
    assert_eq!(next(&mut changes).await, change("y"));
    let id = jobs.list(10).await.unwrap()[0].id;
    assert!(jobs.run_now(id).await.unwrap());
    assert_eq!(next(&mut changes).await, change("y"), "let run sooner");
    assert!(jobs.cancel(id).await.unwrap());
    assert_eq!(next(&mut changes).await, change("y"), "cancelled");
    assert!(!jobs.cancel(id).await.unwrap());
    assert!(changes.try_recv().is_err(), "nothing was there to cancel");
    running.stop().await;
}
