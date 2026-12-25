//! The move (moving-in.md#progress-and-the-report): one job per run, going
//! through [`STEPS`] in order. Each step saves what it did as it goes, so a
//! stop, a failure or a restart goes on from where it was; each is safe to
//! run twice. A step that needs Plex and has no sign-in (forgotten with a
//! restart) waits for one; one that can't reach Plex waits too, asking
//! every minute.
//!
//! The library's care (collections, playlists, edits, artwork, markers,
//! recording rules: [`crate::care`], [`crate::dvr`]) goes between `finding`
//! and `report`: each reads the titles `reading` keeps, with the works
//! `finding` found for them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use backups::Kind;
use catalog::{Brought, NewLibrary, NewLocation};
use integrations::Secret;
use jobs::{BoxFuture, Done, Handler, JobCx, JobError};
use serde_json::json;
use uuid::Uuid;

use crate::folders;
use crate::matches::Matching;
use crate::plex::{self, Item, PlexError, PlexServer, Resource, legacy_episode};
use crate::store::{self, Run, State, Title};
use crate::types::{
    Becomes, Bring, LibraryProgress, MoveStateName, PersonProgress, PersonState, PinOutcome, Progress, StepProgress,
};
use crate::{MOVE, MovingIn, SIGN_IN, STEPS, find};

/// How long a step waits for Plex, or a sign-in, before it asks again.
pub(crate) const ASK_AGAIN: Duration = Duration::from_secs(60);
/// How long finding waits for new libraries' files to be read and
/// identified, between looks.
const LOOK_AGAIN: Duration = Duration::from_secs(30);
/// How long finding waits for files at most, before what's still not
/// found is reported so.
const FILES_AT_MOST_MS: i64 = 12 * 60 * 60 * 1000;
/// Titles found, or states brought, at a time.
const BATCH: i64 = 500;
/// Titles not found listed in the report at most.
const NOT_FOUND_LISTED: i64 = 5000;
/// How long finding waits for TMDB to have Plex's matches, at most, before
/// the move goes on: works that took one are fetched by it all the same.
const MATCHES_AT_MOST_MS: i64 = 30 * 60 * 1000;
/// The jobs that mean a library's files are still being read, and
/// identified.
const SCAN_LOCATION: &str = scan::SCAN_LOCATION;
pub(crate) const MATCH: &str = metadata::MATCH;
/// What a profile picture brought is kept as, for moving in again.
const PICTURE: &str = "profile_picture";

pub(crate) struct Mover(pub(crate) MovingIn);

/// The Plex server a run reads, as it can be reached now.
pub(crate) enum Reached {
    Server(Box<(PlexServer, Secret)>),
    /// No sign-in (a restart forgot it), or the account doesn't own it.
    NeedsSignIn,
    /// It doesn't answer at the run's address.
    Unreachable,
}

/// How a step ended.
pub(crate) enum Step {
    /// Done: on to the next.
    Next,
    /// Waits, then goes on from where it was.
    Wait(Duration, Option<&'static str>),
    /// The run stopped (asked, or the backup failed).
    Stopped,
}

impl Handler for Mover {
    fn kind(&self) -> &'static str {
        MOVE
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let Ok(id) = job.subject.parse::<Uuid>() else { return Ok(Done::Finished) };
            // Before the run is read: one picked up after is another job's.
            let picked_up = self.0.inner.picked_up.load(Ordering::SeqCst);
            self.0.running(id);
            match self.0.run(id, &job, picked_up).await {
                // Picked up since, the run is another job's: this one is
                // done, whatever it stopped at.
                Err(err) if self.0.inner.picked_up.load(Ordering::SeqCst) != picked_up => {
                    tracing::debug!(run = %id, "a move picked up again leaves its stopped job: {err:?}");
                    Ok(Done::Finished)
                }
                ended => ended,
            }
        })
    }

    /// The move failed for good: it stops, saying so, and Move in again
    /// picks it up. One picked up again since goes on.
    fn gave_up<'a>(&'a self, subject: &'a str, error: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let Ok(id) = subject.parse::<Uuid>() else { return Ok(()) };
            self.0.end_gave_up(id, error).await.map_err(|err| err.to_string())
        })
    }
}

/// Whether `bring` leaves `step` out: nothing it brings was chosen, so the
/// run goes past it.
fn left_out(step: &str, bring: Bring) -> bool {
    match step {
        "plays" => !bring.watch_history,
        "collections" | "playlists" => !bring.collections_and_playlists,
        // Edits bring labels and ratings whatever was chosen.
        "artwork" => !bring.matches_and_edits,
        "recordings" => !bring.recording_rules,
        _ => false,
    }
}

/// How far a run has got: the steps done, and what it has read, found and
/// brought.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    /// Those left out aren't counted.
    steps: usize,
    read: u64,
    found: u64,
    brought: usize,
    /// Each person's plays, places and ratings brought.
    states: u64,
}

impl Mark {
    /// At the step at `index`, not yet done.
    fn of(index: usize, bring: Bring, progress: &Progress) -> Self {
        let steps = STEPS.iter().take(index).filter(|step| !left_out(step, bring)).count();
        let brought = progress.libraries.len()
            + progress.people.len()
            + progress.people.iter().map(|p| p.sections_read.len()).sum::<usize>()
            + progress.sections_read.len()
            + progress.plays_read.len()
            + progress.care.done.len();
        let states = progress.people.iter().map(|p| p.watched + p.resume_points + p.ratings).sum();
        Self { steps, read: progress.titles.read, found: progress.titles.found, brought, states }
    }

    /// What was done since `self`, in a short line: "1 step done, 240
    /// titles read"; `None` if nothing was.
    fn did(&self, now: &Self) -> Option<String> {
        let mut parts = Vec::new();
        let steps = now.steps.saturating_sub(self.steps);
        if steps > 0 {
            parts.push(if steps == 1 { "1 step done".to_owned() } else { format!("{steps} steps done") });
        }
        let read = now.read.saturating_sub(self.read);
        if read > 0 {
            parts.push(if read == 1 { "1 title read".to_owned() } else { format!("{read} titles read") });
        }
        let found = now.found.saturating_sub(self.found);
        if found > 0 {
            parts.push(if found == 1 { "1 title found".to_owned() } else { format!("{found} titles found") });
        }
        if parts.is_empty() && (now.brought > self.brought || now.states > self.states) {
            parts.push("part of a step done".to_owned());
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

/// What a person is made under ([`MovingIn::making`]).
fn person_key(plex_user: &str) -> String {
    format!("person:{plex_user}")
}

pub(crate) fn failed(err: impl std::fmt::Display) -> JobError {
    JobError::retry(format!("moving in from Plex: {err}"))
}

impl MovingIn {
    /// Goes on with run `id`, `picked_up` being [`Inner::picked_up`] as
    /// its job began.
    ///
    /// [`Inner::picked_up`]: crate::Inner::picked_up
    async fn run(&self, id: Uuid, job: &JobCx, picked_up: u64) -> Result<Done, JobError> {
        // Where this run began, to say what it did should it end waiting.
        let mut began: Option<Mark> = None;
        let mut artwork = HashMap::new();
        loop {
            let Some(mut run) = self.inner.store.run(id).await.map_err(failed)? else { return Ok(Done::Finished) };
            run.picked_up = Some(picked_up);
            if run.state != store::RUNNING || self.picked_up_since(&run) {
                return Ok(Done::Finished);
            }
            let Some(index) = STEPS.iter().position(|s| *s == run.step) else {
                return Err(JobError::give_up(format!("moving in from Plex: no step {}", run.step)));
            };
            let began = *began.get_or_insert_with(|| Mark::of(index, run.choices.bring, &run.progress));
            started(&mut run, self.now());
            let seen = self.seen(&run);
            if run.progress.pictures_again {
                self.pictures_again(&mut run).await?;
            }
            let step = match run.step.as_str() {
                step if left_out(step, run.choices.bring) => Step::Next,
                "backup" => self.backup(&mut run).await?,
                "libraries" => self.libraries(&mut run).await?,
                "people" => self.people(&mut run).await?,
                "reading" => self.reading(&mut run, job).await?,
                "finding" => self.finding(&mut run, job).await?,
                "plays" => self.plays(&mut run, job).await?,
                "collections" => self.collections(&mut run, job).await?,
                "playlists" => self.playlists(&mut run, job).await?,
                "edits" | "artwork" => self.edits_and_artwork(&mut run, job, &mut artwork).await?,
                "markers" => self.markers(&mut run, job).await?,
                "recordings" => self.recordings(&mut run).await?,
                "report" => {
                    // The move filled the tables (plays, collections, edits):
                    // they're measured again, so queries are planned for
                    // what's there now (ops.md#the-databases-statistics).
                    // Queued before the move reads as finished.
                    if let Err(err) = job.queue(jobs::statistics::STATISTICS, "", jobs::Class::Upkeep).await {
                        tracing::error!("the database's statistics can't be queued after a move in: {err}");
                    }
                    self.write_report(&mut run).await?;
                    return Ok(Done::Finished);
                }
                _ => Step::Next,
            };
            match step {
                Step::Stopped => return Ok(Done::Finished),
                Step::Wait(after, waiting) => {
                    // For History, should this run be listed: what it
                    // waits for, a busy backup among them.
                    if let Some(reason) = waiting.or((run.step == "backup" && !after.is_zero()).then_some("backup")) {
                        job.waiting_for(reason);
                    }
                    // A wait that got nothing done is counted, not listed.
                    if let Some(did) = began.did(&Mark::of(index, run.choices.bring, &run.progress)) {
                        job.summary(did);
                    }
                    if waiting == Some(SIGN_IN) {
                        self.couldnt_sign_in(run.id);
                    }
                    run.progress.waiting = waiting.map(str::to_owned);
                    self.save(&run).await?;
                    // Stopped meanwhile: Stop said so already.
                    if self.stopped(&run).await? {
                        return Ok(Done::Finished);
                    }
                    // What it waits for changed, or it couldn't use the
                    // sign-in it was given, or found out that the account
                    // doesn't own the server.
                    let now = self.seen(&run);
                    if now != seen {
                        let (waits_for, _) = now;
                        self.tell(&run, crate::state_name(&run, waits_for.as_deref())).await?;
                    }
                    // Asked to stop partway: it stopped, rather than waits.
                    if after.is_zero() && job.should_stop() {
                        return Ok(Done::Stopped);
                    }
                    return Ok(Done::Held(after));
                }
                Step::Next => {
                    run.progress.waiting = None;
                    self.job_session().refused = 0;
                    ended(&mut run, self.now());
                    run.step = STEPS[(index + 1).min(STEPS.len() - 1)].to_owned();
                    self.save(&run).await?;
                    if !self.tell(&run, MoveStateName::Running).await? {
                        return Ok(Done::Finished);
                    }
                }
            }
            if job.should_stop() {
                return Ok(Done::Stopped);
            }
        }
    }

    /// Saves the run's step and progress, unless it was stopped and picked
    /// up since its job read it: then what picking up set stands, and
    /// [`Self::stopped`] says so.
    pub(crate) async fn save(&self, run: &Run) -> Result<(), JobError> {
        let _ending = self.inner.ending.read().await;
        if self.picked_up_since(run) {
            return Ok(());
        }
        self.inner.store.save_progress(run.id, &run.step, &run.progress).await.map_err(failed)
    }

    /// Does `write`, which brings something of the run's or keeps what was
    /// brought, unless the run was picked up since its job read it: then an
    /// error, which ends the job. Picking up waits for a write underway, so
    /// none lands after it. `write` takes no lock on [`Inner::ending`]
    /// itself (as [`Self::save`] does), and asks nothing of Plex: a stop
    /// waits for it too.
    ///
    /// [`Inner::ending`]: crate::Inner::ending
    pub(crate) async fn write<F: Future>(&self, run: &Run, write: F) -> Result<F::Output, JobError> {
        let _ending = self.inner.ending.read().await;
        if self.picked_up_since(run) {
            return Err(failed("it was picked up again"));
        }
        Ok(write.await)
    }

    /// Tells of the run being `state`, at its step, and says it goes on;
    /// not one stopped or picked up since: who did told of that already.
    pub(crate) async fn tell(&self, run: &Run, state: MoveStateName) -> Result<bool, JobError> {
        let _ending = self.inner.ending.read().await;
        let going = !self.stopped(run).await?;
        if going {
            self.changed(state, Some(&run.step));
        }
        Ok(going)
    }

    /// Whether the run was stopped meanwhile, or stopped and picked up
    /// again: another job's now.
    pub(crate) async fn stopped(&self, run: &Run) -> Result<bool, JobError> {
        let now = self.inner.store.run(run.id).await.map_err(failed)?;
        Ok(now.is_none_or(|r| r.state != store::RUNNING) || self.picked_up_since(run))
    }

    /// Whether a stopped run was picked up since `run`'s job read it.
    pub(crate) fn picked_up_since(&self, run: &Run) -> bool {
        run.picked_up != Some(self.inner.picked_up.load(Ordering::SeqCst))
    }

    /// Keeps the backup the run made, as [`Self::save`] keeps its progress;
    /// picked up since, the backup alone, if the run has none: the file
    /// stands for it all the same.
    async fn set_backup(&self, run: &Run, backup: &str) -> Result<(), JobError> {
        let _ending = self.inner.ending.read().await;
        if self.picked_up_since(run) {
            return self.inner.store.keep_backup_if_none(run.id, backup).await.map_err(failed);
        }
        self.inner.store.set_backup(run.id, backup, &run.progress).await.map_err(failed)
    }

    // backup --------------------------------------------------------------------

    /// A checked backup before anything is written; a catch-up makes its
    /// own. Picking up a stopped move keeps the one it made.
    async fn backup(&self, run: &mut Run) -> Result<Step, JobError> {
        if run.backup.is_some() {
            return Ok(Step::Next);
        }
        let kind = if run.kind == "first" { Kind::BeforeMovingIn } else { Kind::BeforeCatchingUp };
        if let Some(since) = run.progress.backing_up {
            // The run was at its backup when the server last ran: the backup
            // was made and then restored (Undo), or the server stopped while
            // making it, before or after the file was done. A restore notes
            // the backup it came from in the database it puts in place.
            if self.inner.backups.restored_from_since(since).await.map_err(failed)? {
                return self.undone(run).await;
            }
            let listed = self.inner.backups.list().await.map_err(failed)?;
            let made_since = |k: Kind, after: i64| {
                listed
                    .iter()
                    .filter_map(|l| l.info.as_ref().ok())
                    .filter(|i| i.kind == Some(k) && i.made >= after)
                    .map(|i| i.made)
                    .min()
            };
            let ours = made_since(kind, since);
            if let Some(ours) = ours
                && let Some(made) =
                    listed.iter().find(|l| l.info.as_ref().is_ok_and(|i| i.kind == Some(kind) && i.made == ours))
            {
                // Made, but not kept as the run's before the server stopped.
                run.progress.backing_up = None;
                self.set_backup(run, &made.name).await?;
                run.backup = Some(made.name.clone());
                return Ok(Step::Next);
            }
            // Never finished: made again.
        }
        run.progress.backing_up = Some(self.now());
        self.save(run).await?;
        let made = self.inner.backups.back_up(kind).await;
        run.progress.backing_up = None;
        match made {
            Ok(path) => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.set_backup(run, &name).await?;
                run.backup = Some(name);
                Ok(Step::Next)
            }
            Err(backups::BackupError::Busy) => {
                self.save(run).await?;
                Ok(Step::Wait(LOOK_AGAIN, None))
            }
            Err(err) => {
                // The move doesn't start, and says why (ops.md#backups).
                tracing::error!(run = %run.id, "the backup before moving in couldn't be made: {err}");
                run.progress.backup_error = Some(err.reason().code.to_owned());
                self.save(run).await?;
                self.end_stopped(run, "backup_failed").await?;
                Ok(Step::Stopped)
            }
        }
    }

    /// Undone: the database restored holds the run as it was at its
    /// backup, and it stays stopped rather than start over.
    async fn undone(&self, run: &Run) -> Result<Step, JobError> {
        tracing::info!(run = %run.id, "a move undone by restoring its backup stays stopped");
        self.end_stopped(run, "undone").await?;
        Ok(Step::Stopped)
    }

    /// Stops `run`, saying `why`, forgets the sign-in and tells of it, as
    /// one ([`Inner::ending`]). One stopped meanwhile (Stop told of it), or
    /// picked up again since, is left as it was, and a sign-in since with
    /// it.
    async fn end_stopped(&self, run: &Run, why: &str) -> Result<(), JobError> {
        let _ending = self.inner.ending.write().await;
        if self.picked_up_since(run) {
            return Ok(());
        }
        if self.inner.store.stop_running(run.id, why, self.now()).await.map_err(failed)? {
            self.forget();
            self.changed(MoveStateName::Stopped, Some(&run.step));
        }
        Ok(())
    }

    // libraries -----------------------------------------------------------------

    /// Each Plex library into its library here: one chosen, one an earlier
    /// move made, or a new one made from Plex's folders, whose first scan
    /// is queued.
    async fn libraries(&self, run: &mut Run) -> Result<Step, JobError> {
        let this_computer = sources_local::this_computer(&self.inner.connections).await.map_err(failed)?;
        let defaults = self.inner.catalog.defaults().await.map_err(failed)?;
        for choice in run.choices.libraries.clone() {
            if run.progress.libraries.iter().any(|l| l.section == choice.section) {
                continue;
            }
            if self.stopped(run).await? {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
            let mut progress = LibraryProgress {
                section: choice.section.clone(),
                title: choice.title.clone(),
                ..LibraryProgress::default()
            };
            let earlier = self.inner.store.library(&run.server_id, &choice.section).await.map_err(failed)?;
            let target = match choice.into.or(earlier) {
                Some(id) => match self.inner.catalog.library(id).await.map_err(failed)? {
                    Some(_) => Some(id),
                    None if choice.into.is_some() => {
                        progress.problem = Some("library_gone".to_owned());
                        None
                    }
                    None => None,
                },
                None => None,
            };
            let target = match target {
                Some(id) => Some(id),
                None if progress.problem.is_some() => None,
                None => {
                    let mut locations = Vec::new();
                    for (_, here) in &choice.folders {
                        if tokio::fs::metadata(here).await.is_ok_and(|m| m.is_dir()) {
                            locations.push(NewLocation { connection: this_computer, root: here.clone() });
                        }
                    }
                    let key = format!("library:{}", choice.section);
                    // Made on a try before, and not kept then.
                    let made_before = if run.progress.making.as_ref().is_some_and(|m| m.key == key) {
                        let roots: Vec<PathBuf> = locations.iter().map(|l| PathBuf::from(&l.root)).collect();
                        self.libraries_here()
                            .await
                            .map_err(failed)?
                            .into_iter()
                            .find(|h| h.roots.len() == roots.len() && h.roots.iter().all(|(_, r)| roots.contains(r)))
                            .map(|h| h.id)
                    } else {
                        None
                    };
                    if let Some(id) = made_before {
                        progress.made = true;
                        Some(id)
                    } else if locations.is_empty() {
                        progress.problem = Some("folder_missing".to_owned());
                        None
                    } else {
                        run.progress.making = Some(crate::types::Making { key, ..crate::types::Making::default() });
                        self.save(run).await?;
                        let new = NewLibrary {
                            name: choice.name.clone(),
                            kind: choice.kind.clone(),
                            language: defaults.language.clone(),
                            country: defaults.country.clone(),
                            locations,
                        };
                        let follows = catalog::Follows { language: true, country: true };
                        match self.write(run, self.inner.catalog.add_library_following(new, follows)).await? {
                            Ok(detail) => {
                                progress.made = true;
                                let locations: Vec<Uuid> = detail.locations.iter().map(|l| l.id).collect();
                                if let Some(jobs) = self.inner.jobs.get()
                                    && let Err(err) = scan::queue(jobs, &locations, jobs::Class::New).await
                                {
                                    tracing::error!("a library moving in made can't have its first scan queued: {err}");
                                }
                                Some(detail.library.id)
                            }
                            Err(err) => {
                                tracing::warn!("moving in couldn't make a library: {err}");
                                progress.problem = Some("cant_make".to_owned());
                                None
                            }
                        }
                    }
                }
            };
            if let Some(id) = target {
                let kept = self.inner.store.set_library(&run.server_id, &choice.section, id);
                self.write(run, kept).await?.map_err(failed)?;
            }
            progress.library = target;
            run.progress.libraries.push(progress);
            run.progress.making = None;
            self.save(run).await?;
        }
        let made = run.progress.libraries.iter().filter(|l| l.made).count() as u64;
        let into = run.progress.libraries.iter().filter(|l| l.library.is_some()).count() as u64;
        brought(run, "libraries", into);
        brought(run, "made", made);
        Ok(Step::Next)
    }

    // people --------------------------------------------------------------------

    /// Each Plex person as what they become, before anything of theirs
    /// comes: a profile of the administrator's account with Plex's limits
    /// and PIN, a profile joined, or an account of their own.
    async fn people(&self, run: &mut Run) -> Result<Step, JobError> {
        let needs_pictures = run.choices.people.iter().any(|choice| {
            choice.becomes != Becomes::LeaveOut && !run.progress.people.iter().any(|p| p.plex_user == choice.plex_user)
        });
        let (token, account) = {
            let session = self.session();
            (session.token.clone(), session.account.clone())
        };
        let pictures = if needs_pictures {
            // Only the owner's Home has them.
            if matches!(self.owns(&run.server_id).await, Err(crate::MoveError::NotOwned)) {
                return Ok(Step::Wait(ASK_AGAIN, Some(SIGN_IN)));
            }
            match self.thumbs(token, account).await? {
                Ok(pictures) => Some(pictures),
                Err(wait) => return Ok(wait),
            }
        } else {
            None
        };
        if let Some(hash) = run.choices.admin_pin.clone()
            && !run.progress.people.iter().any(|p| p.becomes.is_some())
            && let Err(err) = self.write(run, self.inner.accounts.set_moved_pin(run.profile, &hash)).await?
        {
            tracing::warn!("the administrator's PIN couldn't be set while moving in: {err}");
        }
        let libraries = self.exact_libraries(run).await?;
        let brought_sections: Vec<String> =
            run.progress.libraries.iter().filter(|l| l.library.is_some()).map(|l| l.section.clone()).collect();
        for choice in run.choices.people.clone() {
            if run.progress.people.iter().any(|p| p.plex_user == choice.plex_user) {
                continue;
            }
            if self.stopped(run).await? {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
            let mut progress = PersonProgress {
                plex_user: choice.plex_user.clone(),
                name: choice.name.clone(),
                becomes: Some(choice.becomes),
                ..PersonProgress::default()
            };
            if choice.becomes == Becomes::LeaveOut {
                progress.state = PersonState::LeftOut;
                run.progress.people.push(progress);
                continue;
            }
            let known = match self.inner.store.person(&run.server_id, &choice.plex_user).await.map_err(failed)? {
                Some((account, profile)) => {
                    self.inner.accounts.profile_by_id(profile).await.map_err(failed)?.map(|_| (account, profile))
                }
                None => None,
            };
            // The one this move was making as it halted, kept once its
            // limits were set, is made as it was, not found again: only
            // its limits, maybe changed since, stay.
            let making = run.progress.making.as_ref().filter(|m| m.key == person_key(&choice.plex_user));
            let limited = known.is_some_and(|(_, profile)| making.and_then(|m| m.profile) == Some(profile));
            let earlier = known.filter(|_| !limited);
            // An account of their own takes neither Plex's limits nor its
            // PIN: it's a member with every library, signing in with a
            // password, as one made by hand.
            let made: Result<(Uuid, Uuid, Option<NewLimits>), String> = if choice.owner {
                Ok((run.account, run.profile, None))
            } else if let Some((account, profile)) = earlier {
                // Found again: it keeps the limits set here.
                Ok((account, profile, None))
            } else {
                match choice.becomes {
                    Becomes::Join => match choice.profile {
                        Some(profile) => match self.inner.accounts.profile_by_id(profile).await.map_err(failed)? {
                            Some(p) if p.account == run.account => Ok((p.account, p.id, None)),
                            _ => Err("cant_make".to_owned()),
                        },
                        None => Err("cant_make".to_owned()),
                    },
                    Becomes::Account => {
                        let name = choice.username.clone().unwrap_or(choice.name.clone());
                        let (id, main) = self.making(run, &person_key(&choice.plex_user)).await?;
                        let made = self.inner.accounts.make_moved_account(id, main, &name, &choice.name);
                        match self.write(run, made).await? {
                            Ok(account) => match account.main() {
                                Some(main) => {
                                    progress.password_needed = true;
                                    Ok((account.id, main.id, None))
                                }
                                None => Err("cant_make".to_owned()),
                            },
                            Err(err) => {
                                tracing::warn!("moving in couldn't make an account: {err}");
                                Err("cant_make".to_owned())
                            }
                        }
                    }
                    _ => {
                        let id = self.making(run, &person_key(&choice.plex_user)).await?.1;
                        let (limits, closed) = limits_for(&choice.limits, &libraries, &brought_sections);
                        // As one: until its limits are set it opens
                        // everything, and another move started in between
                        // would leave it so.
                        let made = async {
                            let made = self.inner.accounts.add_moved_profile(id, run.account, &choice.name).await?;
                            let set = match limited {
                                true => Ok(()),
                                false => self.inner.limits.set(made.id, limits).await.map(|_| ()),
                            };
                            Ok::<_, accounts::AccountsError>((made, NewLimits { closed, set }))
                        };
                        match self.write(run, made).await? {
                            Ok((profile, limits)) => Ok((profile.account, profile.id, Some(limits))),
                            Err(accounts::AccountsError::Conflict(accounts::Clash::TooManyProfiles)) => {
                                Err("too_many_profiles".to_owned())
                            }
                            Err(err) => {
                                tracing::warn!("moving in couldn't make a profile: {err}");
                                Err("cant_make".to_owned())
                            }
                        }
                    }
                }
            };
            match made {
                Ok((account, profile, new)) => {
                    // Only a profile the move makes takes Plex's limits. They
                    // and its PIN come before its picture, which plex.tv may
                    // take a while to give.
                    if let Some(NewLimits { closed, set }) = new {
                        progress.not_kept.extend(choice.limits.not_kept.iter().cloned());
                        if closed {
                            progress.not_kept.push("libraries_closed".to_owned());
                        }
                        if choice.limits.sections.is_none() {
                            progress.not_kept.push("only_libraries_brought".to_owned());
                        }
                        match set {
                            Ok(()) => {}
                            Err(err @ limits::LimitsError::Invalid(_)) => {
                                tracing::warn!("a profile moving in made couldn't have its limits set: {err}");
                                progress.not_kept.push("limits".to_owned());
                            }
                            // Tried again, rather than leave it opening
                            // everything.
                            Err(err) => return Err(failed(err)),
                        }
                    }
                    if !choice.owner {
                        progress.pin = self.give_pin(run, profile, &choice).await?;
                    }
                    if let Some(Thumbs { tv, token, thumbs, .. }) = &pictures
                        && let Some(thumb) = thumbs.get(&choice.plex_user)
                    {
                        self.bring_profile_picture(run, (tv, token, thumb), &choice.plex_user, profile, &mut progress)
                            .await?;
                    }
                    if !choice.owner {
                        let kept = self.inner.store.set_person(&run.server_id, &choice.plex_user, account, profile);
                        self.write(run, kept).await?.map_err(failed)?;
                    }
                    progress.account = Some(account);
                    progress.profile = Some(profile);
                }
                Err(why) => {
                    progress.state = PersonState::Incomplete;
                    progress.why = Some(why);
                }
            }
            run.progress.people.push(progress);
            run.progress.making = None;
            self.save(run).await?;
        }
        let profiles = run.progress.people.iter().filter(|p| p.profile.is_some()).count() as u64;
        brought(run, "people", profiles);
        Ok(Step::Next)
    }

    /// The Home's profile pictures on Plex, by Plex user: their addresses,
    /// read now so a move picked up has fresh ones and the run saved never
    /// holds them, and whether the Home's were listed. Or how the step
    /// waits.
    async fn thumbs(
        &self,
        token: Option<Secret>,
        account: Option<plex::Account>,
    ) -> Result<Result<Thumbs, Step>, JobError> {
        let Some(token) = token else { return Ok(Err(Step::Wait(ASK_AGAIN, Some(SIGN_IN)))) };
        let tv = self.tv().map_err(failed)?;
        let mut thumbs = HashMap::new();
        let mut listed = false;
        if let Some(account) = account
            && let Some(thumb) = account.thumb.filter(|thumb| !thumb.trim().is_empty())
        {
            thumbs.insert(account.id.to_string(), thumb);
        }
        match tv.home_users(&token).await {
            Ok(users) => {
                listed = true;
                thumbs.extend(users.into_iter().filter_map(|user| {
                    Some((user.id.to_string(), user.thumb.filter(|thumb| !thumb.trim().is_empty())?))
                }));
            }
            Err(PlexError::Refused) => return Ok(Err(Step::Wait(ASK_AGAIN, Some(SIGN_IN)))),
            Err(err @ PlexError::Unreachable(_)) => {
                tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                return Ok(Err(Step::Wait(ASK_AGAIN, Some("plex"))));
            }
            Err(err) => tracing::warn!("Plex Home's profile pictures couldn't be listed: {err}"),
        }
        Ok(Ok(Thumbs { tv, token, thumbs, listed }))
    }

    /// Picked up, a move looks again for the profile pictures Plex didn't
    /// give before it stopped (people done aren't made again). It never
    /// holds the move: with no sign-in, or plex.tv or its Home list out of
    /// reach, what's unread stays said.
    async fn pictures_again(&self, run: &mut Run) -> Result<(), JobError> {
        let again: Vec<usize> = (0..run.progress.people.len())
            .filter(|i| {
                let person = &run.progress.people[*i];
                person.profile.is_some() && person.not_kept.iter().any(|n| n == "picture_unread")
            })
            .collect();
        if !again.is_empty() {
            let (token, account) = {
                let session = self.session();
                (session.token.clone(), session.account.clone())
            };
            if let Ok(Thumbs { tv, token, thumbs, listed }) = self.thumbs(token, account).await? {
                for index in again {
                    let mut person = run.progress.people[index].clone();
                    let Some(profile) = person.profile else { continue };
                    let thumb = thumbs.get(&person.plex_user);
                    // The Home's list unread: still unread.
                    if thumb.is_none() && !listed {
                        continue;
                    }
                    person.not_kept.retain(|n| n != "picture_unread");
                    if let Some(thumb) = thumb {
                        let plex_user = person.plex_user.clone();
                        self.bring_profile_picture(run, (&tv, &token, thumb), &plex_user, profile, &mut person).await?;
                    }
                    run.progress.people[index] = person;
                }
            }
        }
        run.progress.pictures_again = false;
        self.save(run).await?;
        Ok(())
    }

    /// Gives `profile` the Plex picture at `thumb`, once: not over a
    /// picture of its own, and not again after a move brought it (one
    /// taken off here since stays off). An initial-only picture isn't
    /// brought; the profile shows its own initial. A picture kept, or a
    /// profile's own, is marked brought; moving in again looks once more
    /// for the rest.
    async fn bring_profile_picture(
        &self,
        run: &Run,
        (tv, token, thumb): (&plex::PlexTv, &Secret, &str),
        plex_user: &str,
        profile: Uuid,
        progress: &mut PersonProgress,
    ) -> Result<(), JobError> {
        let store = &self.inner.store;
        let earlier = store.brought_thing(&run.server_id, PICTURE, plex_user).await.map_err(failed)?;
        if earlier.is_some_and(|thing| thing.target == Some(profile)) {
            return Ok(());
        }
        let accounts = &self.inner.accounts;
        let Some(here) = accounts.profile_by_id(profile).await.map_err(failed)? else { return Ok(()) };
        let mark = || store.set_brought(&run.server_id, PICTURE, plex_user, Some(profile), None);
        if here.picture.is_some() {
            return self.write(run, mark()).await?.map_err(failed);
        }
        let bytes = match tv.profile_picture(token, thumb).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Ok(()),
            Err(
                err @ (PlexError::Unreachable(_) | PlexError::Refused | PlexError::NotFound | PlexError::Forbidden),
            ) => {
                tracing::warn!(%profile, "Plex's profile picture couldn't be read: {err}");
                progress.not_kept.push("picture_unread".to_owned());
                return Ok(());
            }
            // Too large, or at an address the server may not ask.
            Err(err) => {
                tracing::warn!(%profile, "Plex's profile picture can't be brought: {err}");
                progress.not_kept.push("picture_unsupported".to_owned());
                return Ok(());
            }
        };
        match self.write(run, accounts.keep_moved_picture(profile, &bytes)).await? {
            // Kept, or one set here meanwhile: its own, as above.
            Ok(()) => self.write(run, mark()).await?.map_err(failed),
            Err(accounts::AccountsError::Invalid { .. }) => {
                tracing::warn!(%profile, "Plex gave a profile picture of a kind or size profiles can't keep");
                progress.not_kept.push("picture_unsupported".to_owned());
                Ok(())
            }
            Err(err) => Err(failed(err)),
        }
    }

    /// Gives `profile` the Plex PIN typed for `choice`, where it may take
    /// one ([`accounts::Accounts::give_moved_pin`]), and says what became
    /// of it: for a protected Home user, or one whose PIN was typed.
    async fn give_pin(
        &self,
        run: &Run,
        profile: Uuid,
        choice: &store::PersonChoice,
    ) -> Result<Option<PinOutcome>, JobError> {
        if !choice.protected && choice.pin_hash.is_none() {
            return Ok(None);
        }
        let given = self.inner.accounts.give_moved_pin(profile, choice.pin_hash.as_deref());
        Ok(Some(match self.write(run, given).await? {
            Ok(accounts::MovedPin::Kept) => PinOutcome::Kept,
            Ok(accounts::MovedPin::HadOne) => PinOutcome::HadOne,
            Ok(accounts::MovedPin::NotTyped) => PinOutcome::NotTyped,
            Ok(accounts::MovedPin::NotThisProfile) => PinOutcome::NotThisProfile,
            Err(err) => {
                tracing::warn!("a profile moving in brought couldn't have its PIN set: {err}");
                PinOutcome::NotTyped
            }
        }))
    }

    /// The ids for what the move makes for `key`: those kept from a try
    /// before, or new ones, kept before anything is made.
    async fn making(&self, run: &mut Run, key: &str) -> Result<(Uuid, Uuid), JobError> {
        if let Some(making) = &run.progress.making
            && making.key == key
            && let (Some(account), Some(profile)) = (making.account, making.profile)
        {
            return Ok((account, profile));
        }
        let (account, profile) = (self.inner.context.new_id(), self.inner.context.new_id());
        run.progress.making =
            Some(crate::types::Making { key: key.to_owned(), account: Some(account), profile: Some(profile) });
        self.save(run).await?;
        Ok((account, profile))
    }

    /// Each Plex library brought, by its key, to its library here, where
    /// that library holds no more than it: one the move made from it, or
    /// one whose folders are all among its folders. A profile Plex shares
    /// the Plex library with may open those; one holding more stays closed.
    async fn exact_libraries(&self, run: &Run) -> Result<HashMap<String, Uuid>, JobError> {
        let here = self.libraries_here().await.map_err(failed)?;
        let mut exact = HashMap::new();
        for progress in &run.progress.libraries {
            let Some(id) = progress.library else { continue };
            let folders: Vec<PathBuf> = run
                .choices
                .libraries
                .iter()
                .filter(|c| c.section == progress.section)
                .flat_map(|c| c.folders.iter().map(|(_, here)| PathBuf::from(here)))
                .collect();
            // Exactly, not by folded names: on a disk that tells case
            // apart, a library at another spelling holds other files.
            let within = here.iter().find(|h| h.id == id).is_some_and(|h| {
                !h.roots.is_empty() && h.roots.iter().all(|(_, root)| folders.iter().any(|f| root.starts_with(f)))
            });
            // Another Plex library brought into it too makes it hold more.
            let shared = run.progress.libraries.iter().filter(|l| l.library == Some(id)).count() > 1;
            if (progress.made || within) && !shared {
                exact.insert(progress.section.clone(), id);
            }
        }
        Ok(exact)
    }

    // reading -------------------------------------------------------------------

    /// The server, and the token it's read with, for this run: the
    /// sign-in's, which a restart forgets.
    pub(crate) async fn server_for(&self, run: &Run) -> Result<Reached, JobError> {
        let (token, chosen, resources, generation) = {
            let session = self.session();
            (session.token.clone(), session.chosen.clone(), session.resources.clone(), session.generation)
        };
        let Some(token) = token else { return Ok(Reached::NeedsSignIn) };
        if let Some(chosen) = chosen
            && chosen.info.id == run.server_id
        {
            return Ok(Reached::Server(Box::new((chosen.server, chosen.token))));
        }
        // Signed in again without choosing the server. Whether the account
        // owns it comes first: with another's, waiting for the server to
        // answer would get nowhere.
        let Ok(address) = url::Url::parse(&run.address) else { return Ok(Reached::NeedsSignIn) };
        let ours = |resources: &[Resource]| crate::own(resources, &run.server_id).cloned();
        let tv = self.tv().map_err(failed)?;
        let ask = async || match self.listed(&tv, &token, generation).await {
            Ok(listed) => ours(&listed).ok_or(Reached::NeedsSignIn),
            // plex.tv won't list the account's servers: signed in again,
            // perhaps as another account.
            Err(PlexError::Refused | PlexError::Forbidden) => Err(Reached::NeedsSignIn),
            Err(_) => Err(Reached::Unreachable),
        };
        let known = resources.as_deref().and_then(ours);
        let asked = match &known {
            Some(_) => None,
            None => match ask().await {
                Ok(resource) => Some(resource),
                // Known not to own it, when plex.tv last said.
                Err(_) if resources.is_some() => return Ok(Reached::NeedsSignIn),
                Err(why) => return Ok(why),
            },
        };
        // It's asked which it is first, without a token, then read with its
        // own.
        let unknown = PlexServer::new(
            self.inner.context.clone(),
            address.clone(),
            self.inner.client_id.clone(),
            self.inner.budget.clone(),
            &[],
        )
        .await
        .map_err(failed)?;
        match unknown.identity().await {
            Ok(id) if id == run.server_id => {}
            Ok(_) | Err(_) => return Ok(Reached::Unreachable),
        }
        // Listed anew once the server answers: its token may have changed.
        let resource = match (asked, known) {
            (Some(resource), _) => resource,
            (None, known) => match (ask().await, known) {
                (Ok(resource), _) | (Err(Reached::Unreachable), Some(resource)) => resource,
                (Err(why), _) => return Ok(why),
            },
        };
        let token = crate::server_token(&resource, &token);
        let server = PlexServer::new(
            self.inner.context.clone(),
            address,
            self.inner.client_id.clone(),
            self.inner.budget.clone(),
            &[&token],
        )
        .await
        .map_err(failed)?;
        Ok(Reached::Server(Box::new((server, token))))
    }

    /// Reads each brought library's titles, with the administrator's
    /// watch state, then each other person's watch state. What's read is
    /// kept, so a stop goes on from the next library or person.
    async fn reading(&self, run: &mut Run, job: &JobCx) -> Result<Step, JobError> {
        let (server, token) = match self.server_for(run).await? {
            Reached::Server(reached) => *reached,
            Reached::NeedsSignIn => return Ok(Step::Wait(ASK_AGAIN, Some(SIGN_IN))),
            Reached::Unreachable => return Ok(Step::Wait(ASK_AGAIN, Some("plex"))),
        };
        let history = run.choices.bring.watch_history;
        let owner = run.choices.people.iter().find(|p| p.owner).map(|p| p.plex_user.clone());
        let owner_brought = owner
            .as_ref()
            .is_some_and(|o| run.progress.people.iter().any(|p| p.plex_user == *o && p.profile.is_some()));
        for choice in run.choices.libraries.clone() {
            if run.progress.sections_read.contains(&choice.section)
                || !run.progress.libraries.iter().any(|l| l.section == choice.section && l.library.is_some())
            {
                continue;
            }
            let read = self.read_titles(run, &server, &token, &choice).await;
            let (titles, states) = match read {
                Ok(read) => read,
                Err(PlexError::Refused) => return Ok(Step::Wait(ASK_AGAIN, Some(SIGN_IN))),
                // Gone from Plex since the plan, refused (a 403), or an
                // answer that can't be read: the library stays behind,
                // saying so, and the rest comes.
                Err(err @ (PlexError::NotFound | PlexError::Forbidden | PlexError::Unreadable(_))) => {
                    tracing::warn!("a Plex library can't be read while moving in, and stays behind: {err}");
                    if let Some(l) = run.progress.libraries.iter_mut().find(|l| l.section == choice.section) {
                        l.problem = Some("plex_unreadable".to_owned());
                    }
                    run.progress.sections_read.push(choice.section.clone());
                    self.save(run).await?;
                    continue;
                }
                Err(err) => {
                    tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                    return Ok(Step::Wait(ASK_AGAIN, Some("plex")));
                }
            };
            self.write(run, self.inner.store.add_titles(run.id, &titles)).await?.map_err(failed)?;
            if history
                && owner_brought
                && let Some(owner) = &owner
            {
                self.write(run, self.inner.store.add_states(run.id, owner, &states)).await?.map_err(failed)?;
            }
            run.progress.sections_read.push(choice.section.clone());
            run.progress.titles.read += titles.len() as u64;
            self.save(run).await?;
            let going = self.tell(run, MoveStateName::Running).await?;
            if job.should_stop() || !going {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
        }
        if let Some(owner) = &owner
            && let Some(p) = run.progress.people.iter_mut().find(|p| p.plex_user == *owner && p.profile.is_some())
        {
            p.state = PersonState::Read;
            p.sections_read = run.progress.sections_read.clone();
        }
        if !history {
            return Ok(Step::Next);
        }
        let sections: Vec<(String, String)> = run
            .choices
            .libraries
            .iter()
            .filter(|l| run.progress.sections_read.contains(&l.section))
            .map(|l| (l.section.clone(), l.kind.clone()))
            .collect();
        for choice in run.choices.people.clone() {
            if choice.owner {
                continue;
            }
            let Some(index) = run.progress.people.iter().position(|p| p.plex_user == choice.plex_user) else {
                continue;
            };
            let person = &run.progress.people[index];
            if person.profile.is_none()
                || matches!(person.state, PersonState::Read | PersonState::Incomplete | PersonState::LeftOut)
            {
                continue;
            }
            // A PIN typed again as a stopped move was picked up: their
            // profile takes it now, where it may.
            if choice.pin_hash.is_some()
                && person.pin == Some(PinOutcome::NotTyped)
                && let Some(profile) = person.profile
            {
                run.progress.people[index].pin = self.give_pin(run, profile, &choice).await?;
                self.save(run).await?;
            }
            let theirs = match self.person_token(run, &choice, &token).await {
                Ok(Some(theirs)) => theirs,
                Ok(None) => {
                    let person = &mut run.progress.people[index];
                    person.state = PersonState::Incomplete;
                    person.why = Some("needs_pin".to_owned());
                    self.save(run).await?;
                    continue;
                }
                Err(PlexError::Refused) => {
                    let person = &mut run.progress.people[index];
                    person.state = PersonState::Incomplete;
                    person.why = Some("plex_refused".to_owned());
                    self.save(run).await?;
                    continue;
                }
                Err(err) => {
                    tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                    return Ok(Step::Wait(ASK_AGAIN, Some("plex")));
                }
            };
            run.progress.people[index].state = PersonState::Reading;
            self.save(run).await?;
            self.tell(run, MoveStateName::Running).await?;
            for (section, kind) in &sections {
                // Only what Plex shares with them.
                if run.progress.people[index].sections_read.contains(section)
                    || choice.limits.sections.as_ref().is_some_and(|s| !s.contains(section))
                {
                    continue;
                }
                match read_states(&server, &theirs, section, kind).await {
                    Ok(states) => {
                        let kept = self.inner.store.add_states(run.id, &choice.plex_user, &states);
                        self.write(run, kept).await?.map_err(failed)?;
                    }
                    // A library Plex won't open for them: the rest comes,
                    // and the report says some didn't.
                    Err(PlexError::Refused | PlexError::Forbidden | PlexError::NotFound) => {
                        let person = &mut run.progress.people[index];
                        if !person.not_kept.iter().any(|n| n == "history_unread") {
                            person.not_kept.push("history_unread".to_owned());
                        }
                    }
                    Err(err) => {
                        tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                        return Ok(Step::Wait(ASK_AGAIN, Some("plex")));
                    }
                }
                run.progress.people[index].sections_read.push(section.clone());
                self.save(run).await?;
                if job.should_stop() || self.stopped(run).await? {
                    return Ok(Step::Wait(Duration::ZERO, None));
                }
            }
            if run.progress.people[index].state == PersonState::Reading {
                run.progress.people[index].state = PersonState::Read;
            }
            self.save(run).await?;
        }
        Ok(Step::Next)
    }

    /// A Home user's token for the server: kept from when their PIN was
    /// checked, or switched to again (one whose PIN Plex asks for can't
    /// be, after a restart: none).
    pub(crate) async fn person_token(
        &self,
        run: &Run,
        choice: &store::PersonChoice,
        token: &Secret,
    ) -> Result<Option<Secret>, PlexError> {
        let (kept, generation) = {
            let session = self.session();
            (session.people.get(&choice.plex_user).cloned(), session.generation)
        };
        if let Some(kept) = kept {
            return Ok(Some(kept));
        }
        if choice.protected {
            return Ok(None);
        }
        match self.switch_to(token, generation, &run.server_id, &choice.plex_user, &choice.uuid, None).await {
            Ok(theirs) => Ok(Some(theirs)),
            Err(crate::MoveError::Refused) => Err(PlexError::Refused),
            Err(crate::MoveError::Unreachable) => Err(PlexError::Unreachable("plex.tv".to_owned())),
            Err(err) => Err(PlexError::Unreadable(err.to_string())),
        }
    }

    /// A library's titles, with their files as this server sees them, and
    /// the reader's own watch state on them.
    async fn read_titles(
        &self,
        run: &Run,
        server: &PlexServer,
        token: &Secret,
        choice: &store::LibraryChoice,
    ) -> Result<(Vec<Title>, Vec<State>), PlexError> {
        let (listed, with_files) = find::types_of(&choice.kind);
        // A show's ids, for its episodes.
        let mut shows: HashMap<String, Vec<String>> = HashMap::new();
        if listed != with_files {
            for item in all_items(server, token, &choice.section, listed, None).await? {
                shows.insert(item.rating_key.clone(), item.ids());
            }
        }
        let items = all_items(server, token, &choice.section, with_files, None).await?;
        let _ = run;
        let mut titles = Vec::with_capacity(items.len());
        let mut states = Vec::new();
        for item in items {
            let files = item
                .files()
                .into_iter()
                .filter_map(|(file, size)| {
                    let here = folders::mapped(&file, &choice.folders)?;
                    Some((here.to_string_lossy().into_owned(), size))
                })
                .collect();
            let mut show_ids =
                item.grandparent_rating_key.as_ref().and_then(|k| shows.get(k)).cloned().unwrap_or_default();
            let (mut season, mut episode) = (item.parent_index, item.index);
            if let Some((show, s, e)) = item.guid.as_deref().and_then(legacy_episode) {
                if !show_ids.contains(&show) {
                    show_ids.push(show);
                }
                season = season.or(Some(s));
                episode = episode.or(Some(e));
            }
            let kind = match with_files {
                1 => "movie",
                4 => "episode",
                _ => "track",
            };
            if let Some(state) = state_of(&item) {
                states.push(state);
            }
            titles.push(Title {
                rating_key: item.rating_key.clone(),
                section: choice.section.clone(),
                kind: kind.to_owned(),
                title: plex::trimmed(&item.title),
                year: item.year,
                ids: item.ids(),
                show_ids,
                show_title: item.grandparent_title.as_deref().map(plex::trimmed),
                season,
                episode,
                files,
                show_key: item.grandparent_rating_key.clone(),
                season_key: item.parent_rating_key.clone(),
            });
        }
        Ok((titles, states))
    }

    // finding -------------------------------------------------------------------

    /// Finds each title among the works, by its files then by its ids, and
    /// brings each person's state to it as it's found. Waits while new
    /// libraries' files are read and identified, up to a while.
    async fn finding(&self, run: &mut Run, job: &JobCx) -> Result<Step, JobError> {
        let now = self.now();
        let since = *run.progress.finding_since.get_or_insert(now);
        let waits = now - since < FILES_AT_MOST_MS;
        // Asked before looking too: a scan that ends while this looks may
        // have placed a title after it was looked for, so a look begun while
        // one ran is followed by another.
        let settled_before = !waits || !self.settling(run).await?;
        let locations = self.locations().await?;
        let matching = run.choices.bring.matches_and_edits;
        let given_up = run.progress.matching_since.is_some_and(|since| now - since >= MATCHES_AT_MOST_MS);
        let mut again = false;
        let (read, found, pending, matches) = loop {
            if !self.find_pending(run, job, &locations).await? {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
            let (read, found, pending) = self.inner.store.title_counts(run.id).await.map_err(failed)?;
            if !matching {
                self.bring_found(run, &[]).await?;
                break (read, found, pending, Matching::Done);
            }
            // Looked at again only for more titles while files are still
            // read and identified: it reads every title. What could be
            // brought to those there was then.
            if !(again || settled_before || given_up || run.progress.matches_looked != Some(found)) {
                break (read, found, pending, Matching::Waits);
            }
            let matched = self.matches(run, job, &locations).await?;
            if matched.ended == Matching::Stopped {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
            // Ids are on other works now, and files may be here since:
            // titles are looked for again, and those found then have
            // matches too.
            again = matched.changed;
            if again {
                continue;
            }
            // What people have of a title waits for its match, unless the
            // move goes on without.
            let waits = matched.ended == Matching::Waits && !given_up;
            self.bring_found(run, if waits { &matched.left } else { &[] }).await?;
            run.progress.matches_looked = Some(found);
            break (read, found, pending, matched.ended);
        };
        #[cfg(feature = "test-util")]
        if let Some(looked) = &self.inner.looked {
            looked().await;
        }
        // Stopped as it looked: what's left (titles not found for good)
        // is the run's next job's to say. Waiting as it was: the label
        // doesn't come and go.
        if job.should_stop() || self.stopped(run).await? {
            let waiting = (run.progress.waiting.as_deref() == Some("files")).then_some("files");
            return Ok(Step::Wait(Duration::ZERO, waiting));
        }
        run.progress.titles.read = read;
        run.progress.titles.found = found;
        self.save(run).await?;
        self.tell(run, MoveStateName::Running).await?;
        if pending > 0 && waits {
            // Still settling: look again in a while; settled since this
            // began: look once more now, at everything placed.
            if self.settling(run).await? {
                return Ok(Step::Wait(LOOK_AGAIN, Some("files")));
            }
            if !settled_before {
                // As waiting as it was: the label doesn't come and go.
                let waiting = (run.progress.waiting.as_deref() == Some("files")).then_some("files");
                return Ok(Step::Wait(Duration::ZERO, waiting));
            }
        }
        if matches == Matching::Waits && now - *run.progress.matching_since.get_or_insert(now) < MATCHES_AT_MOST_MS {
            return Ok(Step::Wait(LOOK_AGAIN, None));
        }
        self.write(run, self.inner.store.not_found_rest(run.id)).await?.map_err(failed)?;
        run.progress.titles.not_found = pending;
        brought(run, "found", found);
        brought(run, "not_found", pending);
        Ok(Step::Next)
    }

    /// Finds the titles not found yet, bringing each person's state as it
    /// goes; with Plex's matches coming, that waits for them to be on their
    /// works, as a copy may leave for another. `false` when it's to stop.
    async fn find_pending(&self, run: &mut Run, job: &JobCx, locations: &[(Uuid, PathBuf)]) -> Result<bool, JobError> {
        let mut after = String::new();
        loop {
            let pending = self.inner.store.pending(run.id, &after, BATCH).await.map_err(failed)?;
            let Some(last) = pending.last() else { return Ok(true) };
            after = last.rating_key.clone();
            for title in &pending {
                if let Some((work, how)) = self.find_title(title, locations).await? {
                    let found = self.inner.store.found(run.id, &title.rating_key, work.work, work.copy, how);
                    self.write(run, found).await?.map_err(failed)?;
                }
            }
            if !run.choices.bring.matches_and_edits {
                self.bring_found(run, &[]).await?;
            }
            if job.should_stop() || self.stopped(run).await? {
                return Ok(false);
            }
        }
    }

    /// Whether the move's libraries' files are still being read or
    /// identified: a scan of one of their locations, or a match of one of
    /// them, queued, running or waiting out a failure.
    pub(crate) async fn settling(&self, run: &Run) -> Result<bool, JobError> {
        let Some(jobs) = self.inner.jobs.get() else { return Ok(false) };
        let libraries: Vec<Uuid> = run.progress.libraries.iter().filter_map(|l| l.library).collect();
        let mut locations = Vec::new();
        for here in self.libraries_here().await.map_err(failed)? {
            if libraries.contains(&here.id) {
                locations.extend(here.roots.iter().map(|(id, _)| id.to_string()));
            }
        }
        if !jobs.queued(SCAN_LOCATION, &locations).await.map_err(failed)?.is_empty() {
            return Ok(true);
        }
        // Their titles opened, each matched on its own (`library/work`).
        let mut libraries: Vec<String> = libraries.iter().map(Uuid::to_string).collect();
        if !jobs.parts_queued(MATCH, &libraries).await.map_err(failed)?.is_empty() {
            return Ok(true);
        }
        // And the server-wide match, whose subject is none.
        libraries.push(String::new());
        Ok(!jobs.queued(MATCH, &libraries).await.map_err(failed)?.is_empty())
    }

    /// This computer's locations: their ids and folders.
    async fn locations(&self) -> Result<Vec<(Uuid, PathBuf)>, JobError> {
        let here = self.libraries_here().await.map_err(failed)?;
        let mut roots: Vec<(Uuid, PathBuf)> = here.into_iter().flat_map(|h| h.roots).collect();
        // The deepest first: a file in a folder inside another location is
        // that one's.
        roots.sort_by_key(|(_, root)| std::cmp::Reverse(root.components().count()));
        Ok(roots)
    }

    /// The work a title is: by one of its files, then by its ids; never by
    /// its title alone. Music only by its files.
    async fn find_title(
        &self,
        title: &Title,
        locations: &[(Uuid, PathBuf)],
    ) -> Result<Option<(catalog::FoundWork, &'static str)>, JobError> {
        let catalog = &self.inner.catalog;
        for (file, size) in &title.files {
            if let Some(found) = self.find_file(file, *size, locations).await? {
                return Ok(Some((found, "file")));
            }
        }
        if title.kind == "track" {
            return Ok(None);
        }
        for id in &title.ids {
            let Some((provider, value)) = id.split_once(':') else { continue };
            if let Some(found) = catalog.work_by_id(&title.kind, provider, value).await.map_err(failed)? {
                return Ok(Some((found, "ids")));
            }
        }
        if title.kind == "episode"
            && let (Some(season), Some(episode)) = (title.season, title.episode)
        {
            for id in &title.show_ids {
                let Some((provider, value)) = id.split_once(':') else { continue };
                if let Some(show) = catalog.work_by_id("show", provider, value).await.map_err(failed)?
                    && let Some(found) = catalog.episode_of(show.work, season, episode).await.map_err(failed)?
                {
                    return Ok(Some((found, "ids")));
                }
            }
        }
        Ok(None)
    }

    /// The work and copy the file at `file` is, of `size` bytes.
    pub(crate) async fn find_file(
        &self,
        file: &str,
        size: i64,
        locations: &[(Uuid, PathBuf)],
    ) -> Result<Option<catalog::FoundWork>, JobError> {
        let catalog = &self.inner.catalog;
        let file = PathBuf::from(file);
        let Some((location, root)) = locations.iter().find(|(_, root)| folders::within(&file, root)) else {
            return Ok(None);
        };
        let names: Vec<String> = file
            .components()
            .skip(root.components().count())
            .filter_map(|c| c.as_os_str().to_str())
            .map(str::to_owned)
            .collect();
        let path = names.join("/");
        if let Some(found) = catalog.work_of_file(*location, &path, size).await.map_err(failed)? {
            return Ok(Some(found));
        }
        // Plex's spelling, where the disk's differs in case or form.
        let folded = folders::fold(&path);
        let same = catalog.works_of_size(*location, size).await.map_err(failed)?;
        Ok(same.into_iter().find(|(here, _)| folders::fold(here) == folded).map(|(_, found)| found))
    }

    /// Brings what's read of each person to the titles found so far, but
    /// those on the works of `held`.
    async fn bring_found(&self, run: &mut Run, held: &[Uuid]) -> Result<(), JobError> {
        let profiles: HashMap<String, Uuid> =
            run.progress.people.iter().filter_map(|p| Some((p.plex_user.clone(), p.profile?))).collect();
        loop {
            let batch = self.inner.store.to_bring(run.id, held, BATCH).await.map_err(failed)?;
            if batch.is_empty() {
                return Ok(());
            }
            let mut by_person: BTreeMap<String, Vec<&store::ToBring>> = BTreeMap::new();
            for item in &batch {
                by_person.entry(item.person.clone()).or_default().push(item);
            }
            for (person, items) in by_person {
                let done: Vec<(String, String)> =
                    items.iter().map(|i| (i.rating_key.clone(), person.clone())).collect();
                let mut progress = run.progress.clone();
                // Marked brought and counted in the same write: halted in
                // between, it would be brought again, over what changed here
                // since, and the report's counts would be short.
                let bring = async {
                    let mut tx = self.inner.store.db().write().await.map_err(failed)?;
                    let mut changes = None;
                    if let Some(profile) = profiles.get(&person) {
                        let brought: Vec<Brought> = items
                            .iter()
                            .map(|i| Brought {
                                work: i.work,
                                copy: i.copy,
                                views: i.views,
                                last_viewed: i.last_viewed,
                                position: i.position,
                                rating: i.rating,
                            })
                            .collect();
                        let (counts, changed) =
                            self.inner.catalog.bring(&mut tx, *profile, &brought).await.map_err(failed)?;
                        changes = Some(changed);
                        if let Some(p) = progress.people.iter_mut().find(|p| p.plex_user == person) {
                            p.watched += counts.watched;
                            p.resume_points += counts.resume_points;
                            p.ratings += counts.ratings;
                        }
                    }
                    store::Store::set_states_brought_in(&mut tx, run.id, &done, &run.step, &progress)
                        .await
                        .map_err(failed)?;
                    tx.commit().await.map_err(failed)?;
                    if let Some(changes) = changes {
                        self.inner.catalog.tell_brought(changes);
                    }
                    Ok::<_, JobError>(())
                };
                self.write(run, bring).await??;
                run.progress = progress;
            }
        }
    }

    // plays ---------------------------------------------------------------------

    /// Brings each Home user's plays into History (moving-in.md#watch-state-and-history),
    /// read from the server's history as its administrator, by the server's
    /// own account id for them: 1 for its owner, their plex.tv id for the
    /// rest. Friends aren't asked for, and a play of anyone else is left
    /// out. A play of a title found comes, with when and on which device;
    /// one of a title not found (or no longer on Plex) in a library brought
    /// is counted as not found; one in a library left out, or older than
    /// History keeps plays, isn't brought. Each is named by its history id,
    /// so a stop, or moving in again, brings none twice.
    async fn plays(&self, run: &mut Run, job: &JobCx) -> Result<Step, JobError> {
        let (server, token) = match self.server_for(run).await? {
            Reached::Server(reached) => *reached,
            Reached::NeedsSignIn => return Ok(Step::Wait(ASK_AGAIN, Some(SIGN_IN))),
            Reached::Unreachable => return Ok(Step::Wait(ASK_AGAIN, Some("plex"))),
        };
        let keep = playback::history::history_kept(self.inner.store.db()).await.map_err(failed)?;
        let cutoff = playback::history::history_cutoff(&self.inner.context, keep);
        // What the devices are called; plays say only their ids.
        let devices: HashMap<i64, String> = match server.devices(&token).await {
            Ok(devices) => devices
                .into_iter()
                .filter_map(|d| {
                    let name = plex::trimmed_to(&d.name, 200);
                    let name =
                        if name.is_empty() { plex::trimmed_to(d.platform.as_deref().unwrap_or(""), 200) } else { name };
                    Some((d.id?, name))
                })
                .collect(),
            Err(PlexError::Refused) => return Ok(Step::Wait(ASK_AGAIN, Some(SIGN_IN))),
            Err(PlexError::Unreachable(err)) => {
                tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                return Ok(Step::Wait(ASK_AGAIN, Some("plex")));
            }
            // Plays come without their devices' names.
            Err(_) => HashMap::new(),
        };
        let libraries: HashMap<String, Uuid> =
            run.progress.libraries.iter().filter_map(|l| Some((l.section.clone(), l.library?))).collect();
        // The libraries whose titles were read: one Plex wouldn't give
        // has none, and its plays aren't of titles not found.
        let readable: HashSet<String> = run
            .progress
            .sections_read
            .iter()
            .filter(|s| !run.progress.libraries.iter().any(|l| l.section == **s && l.problem.is_some()))
            .cloned()
            .collect();
        for choice in run.choices.people.clone() {
            if run.progress.plays_read.contains(&choice.plex_user) {
                continue;
            }
            let Some(index) = run.progress.people.iter().position(|p| p.plex_user == choice.plex_user) else {
                continue;
            };
            let Some(profile) = run.progress.people[index].profile else {
                run.progress.plays_read.push(choice.plex_user.clone());
                continue;
            };
            let account =
                if choice.owner { Some(1) } else { choice.plex_user.parse::<i64>().ok().filter(|id| *id > 1) };
            let (mut there, mut not_found) = (0u64, 0u64);
            let mut seen = HashSet::new();
            if let Some(account) = account {
                // Paged by when they were watched, each page at or before
                // the oldest the last one held: a play gone from Plex
                // meanwhile shifts none past. Those of that oldest second
                // are read again, and counted once (`seen`).
                let since = cutoff.map(|c| c.div_euclid(1000));
                let (mut before, mut start, mut read) = (None::<i64>, 0u32, 0u32);
                // A Plex that ignores `viewedAt<` gives a page newer than
                // asked: paged by place from then on.
                let mut by_place = false;
                loop {
                    let (page, total) = match server.plays(&token, account, since, before, start).await {
                        Ok(page) => page,
                        Err(PlexError::Refused) => return Ok(Step::Wait(ASK_AGAIN, Some(SIGN_IN))),
                        Err(err @ (PlexError::NotFound | PlexError::Unreadable(_) | PlexError::Forbidden)) => {
                            tracing::warn!("Plex's history can't be read while moving in, and stays behind: {err}");
                            let person = &mut run.progress.people[index];
                            if !person.not_kept.iter().any(|n| n == "plays_unread") {
                                person.not_kept.push("plays_unread".to_owned());
                            }
                            break;
                        }
                        Err(err) => {
                            tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                            return Ok(Step::Wait(ASK_AGAIN, Some("plex")));
                        }
                    };
                    let got = page.len() as u32;
                    read = read.saturating_add(got);
                    let keys: Vec<&str> = page.iter().filter_map(|p| p.rating_key.as_deref()).collect();
                    let titles = self.inner.store.titles(run.id, &keys).await.map_err(failed)?;
                    // Newest first: past the oldest kept, the rest are older.
                    let mut past = false;
                    let mut bring = Vec::new();
                    for play in &page {
                        // Only theirs, whatever Plex answered.
                        if play.account_id != Some(account) {
                            continue;
                        }
                        let Some(at) = play.viewed_at.filter(|at| *at > 0).map(|at| at.saturating_mul(1000)) else {
                            continue;
                        };
                        if cutoff.is_some_and(|cutoff| at < cutoff) {
                            past = true;
                            continue;
                        }
                        let Some(rating_key) = play.rating_key.as_deref() else { continue };
                        let plex_play = match play.id() {
                            Some(id) => format!("{}:{id}", run.server_id),
                            // Without one, by whose, what and when.
                            None => format!("{}:{account}:{rating_key}:{at}", run.server_id),
                        };
                        // Read again at a page's edge: each is counted once.
                        if !seen.insert(plex_play.clone()) {
                            continue;
                        }
                        let Some(title) = titles.get(rating_key) else {
                            // No longer on Plex: not found, if its library
                            // was read.
                            if play.section.as_ref().is_some_and(|s| readable.contains(s)) {
                                not_found += 1;
                            }
                            continue;
                        };
                        let Some(work) = title.work else {
                            not_found += 1;
                            continue;
                        };
                        bring.push(catalog::BroughtPlay {
                            plex_play,
                            work,
                            copy: title.copy,
                            library: libraries.get(&title.section).copied(),
                            at,
                            device: play.device_id.and_then(|d| devices.get(&d)).cloned().unwrap_or_default(),
                        });
                    }
                    there += self.write(run, self.inner.catalog.bring_plays(profile, &bring)).await?.map_err(failed)?;
                    // The next page: at or before this one's oldest, those
                    // of that second read again; or, a page all of one
                    // second, further into it.
                    let oldest = page.iter().filter_map(|p| p.viewed_at).filter(|at| *at > 0).min();
                    let newest = page.iter().filter_map(|p| p.viewed_at).max();
                    let last = got == 0 || past || start.saturating_add(got) >= total || read >= plex::ITEMS_AT_MOST;
                    let Some(oldest) = oldest.filter(|_| !last) else { break };
                    if !by_place && before.is_some_and(|before| newest > Some(before)) {
                        tracing::warn!("Plex's history isn't paged by when, read by place instead");
                        (by_place, before, start) = (true, None, start.saturating_add(got));
                    } else if by_place || before == Some(oldest) {
                        start = start.saturating_add(got);
                    } else {
                        (before, start) = (Some(oldest), 0);
                    }
                    // A stop goes on from this person's first play, and
                    // what came is found brought.
                    if job.should_stop() || self.stopped(run).await? {
                        self.save(run).await?;
                        return Ok(Step::Wait(Duration::ZERO, None));
                    }
                }
            }
            let person = &mut run.progress.people[index];
            person.plays = there;
            person.plays_not_found = not_found;
            run.progress.plays_read.push(choice.plex_user.clone());
            self.save(run).await?;
            let going = self.tell(run, MoveStateName::Running).await?;
            if job.should_stop() || !going {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
        }
        let plays = run.progress.people.iter().map(|p| p.plays).sum();
        brought(run, "plays", plays);
        Ok(Step::Next)
    }

    // report --------------------------------------------------------------------

    /// What came over and what didn't, kept a week; the sign-in is
    /// forgotten as the move ends.
    async fn write_report(&self, run: &mut Run) -> Result<(), JobError> {
        ended(run, self.now());
        self.write(run, self.inner.store.prune_brought(&run.server_id)).await?.map_err(failed)?;
        let counts = self.inner.store.section_counts(run.id).await.map_err(failed)?;
        let not_found = self.inner.store.not_found(run.id, NOT_FOUND_LISTED).await.map_err(failed)?;
        let libraries: Vec<serde_json::Value> = run
            .progress
            .libraries
            .iter()
            .map(|l| {
                let (titles, found) =
                    counts.iter().find(|(s, _, _)| *s == l.section).map_or((0, 0), |(_, all, found)| (*all, *found));
                let missing: Vec<serde_json::Value> = not_found
                    .iter()
                    .filter(|n| n.section == l.section)
                    .map(|n| {
                        // Why, as a code the client words, with what to do.
                        let why = match (n.had_files, n.had_ids) {
                            (true, _) => "file_not_here",
                            (false, true) => "not_identified",
                            (false, false) => "nothing_to_find_by",
                        };
                        json!({
                            "kind": n.kind, "title": n.title, "year": n.year, "show": n.show_title,
                            "season": n.season, "episode": n.episode, "why": why,
                        })
                    })
                    .collect();
                json!({
                    "section": l.section, "title": l.title, "library": l.library, "made": l.made,
                    "problem": l.problem, "titles": titles, "found": found,
                    "not_found": titles.saturating_sub(found), "titles_not_found": missing,
                    "collections": l.collections, "edited": l.edited, "pictures": l.pictures, "markers": l.markers,
                })
            })
            .collect();
        let report = json!({
            "run": run.id,
            "kind": run.kind,
            "server_name": run.server_name,
            "started": run.started,
            "ended": self.now(),
            "backup": run.backup,
            "libraries": libraries,
            "people": run.progress.people,
            "titles": run.progress.titles,
            "steps": run.progress.steps,
            "bring": run.choices.bring,
            "care": care_report(&run.progress.care),
        });
        self.save(run).await?;
        // Forgotten as the run reads as finished, so no one sees a finished
        // move still signed in ([`Inner::ending`]); a stopped run forgot it
        // already, and a sign-in since is kept.
        {
            let _ending = self.inner.ending.write().await;
            if self.picked_up_since(run)
                || !self.inner.store.finish(run.id, &report, self.now()).await.map_err(failed)?
            {
                // Stopped as it ended: Stop said so already.
                return Ok(());
            }
            self.forget();
            // Told before another can begin.
            self.changed(MoveStateName::Finished, Some("report"));
        }
        // What it read goes once it reads as finished, not holding
        // [`Inner::ending`]: a big move's take a while, and the move's
        // state waits for that. Left, the next start clears it.
        if let Err(err) = self.inner.store.forget_finished().await {
            tracing::warn!(run = %run.id, "what a finished move read couldn't be cleared yet: {err}");
        }
        tracing::info!(run = %run.id, "moving in from Plex finished");
        Ok(())
    }
}

/// What the care steps brought, for the report: `done` is the steps' own.
fn care_report(care: &crate::types::Care) -> serde_json::Value {
    let mut care = serde_json::to_value(care).unwrap_or_default();
    if let Some(care) = care.as_object_mut() {
        care.remove("done");
    }
    care
}

/// Every item of `kind` in a library, a page at a time.
pub(crate) async fn all_items(
    server: &PlexServer,
    token: &Secret,
    section: &str,
    kind: u8,
    filter: Option<&str>,
) -> Result<Vec<Item>, PlexError> {
    let mut items = Vec::new();
    let mut start = 0u32;
    loop {
        let (page, total) = server.items(token, section, kind, filter, start, plex::PAGE).await?;
        let n = page.len() as u32;
        items.extend(page);
        start += n;
        if n == 0 || start >= total || start >= plex::ITEMS_AT_MOST {
            return Ok(items);
        }
    }
}

/// A person's watch state on an item, if they have any.
fn state_of(item: &Item) -> Option<State> {
    let views = item.view_count.unwrap_or(0).max(0);
    let position = item.view_offset.filter(|p| *p > 0);
    // Plex's ratings are 0 to 10; a 0 is no rating.
    let rating = item.user_rating.map(|r| r.round() as i64).filter(|r| (1..=10).contains(r));
    if views == 0 && position.is_none() && rating.is_none() {
        return None;
    }
    Some(State {
        rating_key: item.rating_key.clone(),
        views,
        last_viewed: item.last_viewed_at.map(|s| s.saturating_mul(1000)),
        position,
        rating,
    })
}

/// A person's states in a library: what they watched, are part way
/// through, and rated, as they see it.
async fn read_states(server: &PlexServer, token: &Secret, section: &str, kind: &str) -> Result<Vec<State>, PlexError> {
    let (_, with_files) = find::types_of(kind);
    let mut states: BTreeMap<String, State> = BTreeMap::new();
    // Plex's `>>=` is greater than: every rating, half a star (1) up.
    for filter in ["unwatched=0", "inProgress=1", "userRating>>=0"] {
        for item in all_items(server, token, section, with_files, Some(filter)).await? {
            if let Some(state) = state_of(&item) {
                states.insert(state.rating_key.clone(), state);
            }
        }
    }
    Ok(states.into_values().collect())
}

fn started(run: &mut Run, now: i64) {
    if !run.progress.steps.iter().any(|s| s.step == run.step) {
        run.progress.steps.push(StepProgress { step: run.step.clone(), started: Some(now), ..StepProgress::default() });
    }
}

fn ended(run: &mut Run, now: i64) {
    if let Some(step) = run.progress.steps.iter_mut().find(|s| s.step == run.step) {
        step.ended.get_or_insert(now);
    }
}

pub(crate) fn brought(run: &mut Run, what: &str, n: u64) {
    if let Some(step) = run.progress.steps.iter_mut().find(|s| s.step == run.step) {
        step.brought.insert(what.to_owned(), n);
    }
}

/// The limits of a profile the move made.
struct NewLimits {
    /// Whether a library shared with it on Plex stayed closed.
    closed: bool,
    set: Result<(), limits::LimitsError>,
}

/// A new profile's limits from Plex's: its libraries those shared with it
/// (every library, for one Plex shared every library with: each brought)
/// that came over into a library holding no more ([`MovingIn::exact_libraries`]),
/// and whether any shared stayed closed.
fn limits_for(
    plan: &crate::types::PlanLimits,
    libraries: &HashMap<String, Uuid>,
    brought: &[String],
) -> (limits::Limits, bool) {
    let mut closed = false;
    // Every Plex library shared is every library brought, never every
    // library here: one that wasn't on Plex stays closed to them.
    let sections = plan.sections.as_deref().unwrap_or(brought);
    let limits = limits::Limits {
        libraries: Some({
            let mut ids: Vec<Uuid> = sections
                .iter()
                .filter_map(|s| {
                    let id = libraries.get(s).copied();
                    closed |= id.is_none();
                    id
                })
                .collect();
            ids.sort();
            ids.dedup();
            ids
        }),
        age: plan.age.map(|age| limits::AgeLimit::Age { age }),
        unrated: plan.age.is_some() && plan.unrated,
        hidden: plan.hidden.clone(),
        shown: plan.shown.clone(),
        // As the plan read Plex's filters: labels beside a rating show as
        // well as what the age allows, alone only labeled works show.
        show: if plan.shown.is_empty() { limits::ShowMode::default() } else { plan.show },
        ..limits::Limits::default()
    };
    (limits, closed)
}

/// The Home's profile pictures on Plex ([`MovingIn::thumbs`]).
struct Thumbs {
    tv: plex::PlexTv,
    token: Secret,
    /// Their addresses, by Plex user.
    thumbs: HashMap<String, String>,
    /// Whether the Home's users were listed, not just the owner.
    listed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_says_what_the_run_did_or_nothing() {
        let mut progress = Progress::default();
        let all = Bring::default();
        let began = Mark::of(3, all, &progress);
        assert_eq!(began.did(&Mark::of(3, all, &progress)), None, "a wait that did nothing is only counted");
        progress.titles.read = 240;
        progress.titles.found = 1;
        assert_eq!(
            began.did(&Mark::of(4, all, &progress)).as_deref(),
            Some("1 step done, 240 titles read, 1 title found")
        );
        let mut cared = Progress::default();
        cared.care.done.push("collections:1".to_owned());
        assert_eq!(began.did(&Mark::of(3, all, &cared)).as_deref(), Some("part of a step done"));
    }

    #[test]
    fn steps_left_out_arent_counted_as_done() {
        let progress = Progress::default();
        let at = |step: &str| STEPS.iter().position(|s| *s == step).unwrap();
        let did = |from: &str, to: &str, bring: Bring| {
            Mark::of(at(from), bring, &progress).did(&Mark::of(at(to), bring, &progress))
        };
        let all = Bring::default();
        assert_eq!(did("plays", "markers", all).as_deref(), Some("5 steps done"));
        // Edits are done whatever was chosen: they bring labels too.
        let none = Bring {
            watch_history: false,
            collections_and_playlists: false,
            matches_and_edits: false,
            recording_rules: false,
        };
        assert_eq!(did("plays", "markers", none).as_deref(), Some("1 step done"));
        assert_eq!(did("plays", "edits", none), None, "only steps left out: nothing was done");
        let no_lists = Bring { collections_and_playlists: false, ..all };
        assert_eq!(did("plays", "edits", no_lists).as_deref(), Some("1 step done"));
    }
}
