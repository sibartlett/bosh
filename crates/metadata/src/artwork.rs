//! Fetching artwork (catalog.md#artwork): the [`FETCH`] job downloads each
//! work's chosen picture of each kind into the [`Blobs`] store, and the
//! provider's new best where another of its pictures is shown (which takes
//! over once fetched), then the photos of the people credited
//! (catalog.md#people). What's seen first comes first: posters of movies
//! and shows, then their other pictures, then seasons', then episodes'
//! stills ([`Catalog::artwork_to_fetch`]); the list is read from the top
//! whenever what was read runs out, so posters recorded during a run come
//! ahead of the stills it has left. Pictures are fetched continuously,
//! as many at once as [`PICTURE_LIMITS`] lets, each started as another
//! ends, and pages showing works are told of those fetched as they come,
//! at most every [`TELL_EVERY`]. A picture an administrator looks at to
//! choose is fetched as they wait ([`Fetcher::fetch_now`]).
//!
//! Pictures come from where the provider said, which is untrusted: each is
//! fetched through an [`OutsideClient`] that reaches only the public
//! internet (redirects too), in bounded time and size, and is kept only if
//! its own bytes say it's a JPEG, PNG, WebP or GIF ([`picture`]). One that
//! can't be fetched is tried again later, waiting longer each time, or a
//! week when trying soon won't help, as the catalog keeps
//! ([`Catalog::fetch_later`]).
//!
//! A blob that can't be written ends the run once those being fetched are
//! written, and a server that asks to slow down leaves the rest for the
//! next run. A picture server that fails [`OUTAGE_IN_A_ROW`] times in a
//! row, for now, is taken as down for [`OUTAGE_WAIT`]: its pictures are
//! passed over, not tried and put off one by one, by this run and those
//! after it, however they were queued, while other servers' are fetched. A
//! run that fetched nothing, every server it needed down, waits until the
//! first of them is due to be tried again: a run queued again while one is
//! under way (as matching does) starts at once, but passes over the servers
//! still down, so no outage's wait is cut short.
//!
//! The job is queued as each batch of works is matched, so posters come
//! while the rest are matched; after a run of matching that matched
//! something; and on a schedule. It finds its own work in the catalog.
//! Pictures are kept as the provider gives them; a poster's or an
//! episode's still's card copies ([`crate::resize::CARD_WIDTHS`]) are made
//! beside the run as each is fetched, so grids are served them from the
//! cache.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use catalog::{ArtworkOwner, Catalog, CatalogError, PhotoToFetch, ToFetch};
use context::Context;
use futures_util::{StreamExt, stream};
use integrations::{Budget, Call, Limits, OutsideClient, OutsideError, Reach, Redactor, StatusCode};
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use crate::blobs::Blobs;
use crate::{Announcer, WorksChange};

/// The job that fetches chosen pictures; its subject is empty.
pub const FETCH: &str = "metadata.artwork";
/// How often the catalog is looked at for pictures to fetch.
pub const FETCH_EVERY: Duration = Duration::from_secs(5 * 60);
/// The largest picture kept.
pub const PICTURE_AT_MOST: usize = 20 * 1024 * 1024;
/// How long one picture may take to fetch.
pub const PICTURE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long one may take, waiting its turn in the budget included.
const PICTURE_WAITS_AT_MOST: Duration = Duration::from_secs(2 * 60);
/// Pictures read from the catalog at a time.
const PAGE: u32 = 32;
/// Pictures fetched at once: as many as the picture client's budget lets
/// at once ([`PICTURE_LIMITS`]).
const AT_ONCE: usize = PICTURE_LIMITS.at_once as usize;
/// How often, at most, pages showing works are told of the pictures
/// fetched while a run goes on; the first is told at once, the rest at its
/// end.
pub const TELL_EVERY: Duration = Duration::from_secs(2);
/// Pictures fetched before the list is read again after it was found
/// short, while others are still being fetched: not after each one.
const READ_AGAIN_AFTER: usize = AT_ONCE / 2;
/// Pictures a run tries and leaves, before it ends for the next run to
/// start afresh: each page reads past them.
const TRIED_AT_MOST: usize = 1024;
/// Pictures of servers taken as down that a run passes over, before it
/// ends: each page reads past them too.
const PASSED_AT_MOST: usize = 4096;
/// A picture server whose pictures fail this many times in a row, for
/// now, is taken as down for the rest of the run: well above how many are
/// fetched at once, so a moment's trouble with those in flight together
/// isn't taken as an outage.
pub const OUTAGE_IN_A_ROW: usize = 3 * AT_ONCE;
/// How long a run that found every picture's server down waits before
/// the next.
pub const OUTAGE_WAIT: Duration = Duration::from_secs(30 * 60);
/// The least a run that found every server down waits.
const HELD_AT_LEAST: Duration = Duration::from_secs(60);
/// The kinds of picture whose card copies are made as they're fetched:
/// posters, and episodes' stills.
const CARD_KINDS: &[&str] = &["poster", "thumb"];

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    /// What's fetched can't be kept: the run ends, rather than fetch
    /// everything to throw it away.
    #[error("{0}")]
    Blobs(String),
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fetched {
    /// Pictures now in the blob store.
    pub fetched: usize,
    /// Pictures that couldn't be: tried again later.
    pub failed: usize,
    /// Pictures that changed while they were fetched: left for later.
    pub stale: usize,
    /// A server asked to slow down: the rest wait for the next run.
    pub slowed: bool,
    /// Pictures passed over, their server taken as down: they wait
    /// [`OUTAGE_WAIT`], for the next run.
    pub down: usize,
    /// It stopped early, as asked.
    pub stopped: bool,
    /// Logos kept without a tone that had theirs read
    /// ([`crate::tone::read_kept`]).
    pub toned: usize,
}

/// Why a picture couldn't be fetched.
struct Failure {
    why: String,
    /// Trying again soon won't help.
    for_good: bool,
    /// It was fetched, but the blob store couldn't take it.
    store: bool,
}

impl Failure {
    fn now(why: impl Into<String>) -> Self {
        Self { why: why.into(), for_good: false, store: false }
    }

    fn for_good(why: impl Into<String>) -> Self {
        Self { why: why.into(), for_good: true, store: false }
    }
}

/// What became of one picture.
enum Outcome {
    Kept {
        hash: String,
        width: u32,
        height: u32,
        /// A logo's tone, read as it's kept.
        tone: Option<crate::tone::Tone>,
    },
    Failed(Failure),
    /// Not asked for: the budget waits after a server asked to slow down.
    Later,
    /// Not asked for: the blob store couldn't take one before it.
    Skipped,
    /// Not asked for: its server is down.
    Down,
}

/// Fetches pictures, and runs [`FETCH`] jobs.
pub struct Fetcher {
    catalog: Catalog,
    blobs: Blobs,
    http: OutsideClient,
    announcer: Announcer,
    /// Servers taken as down, until when (on the clock's elapsed time):
    /// passed over until then.
    down_until: std::sync::Mutex<HashMap<String, Duration>>,
}

/// What the picture client may send: TMDB's pictures come from a content
/// delivery network, which takes more than its API does; one that asks
/// to slow down is still waited for (integrations.md#budgets).
pub const PICTURE_LIMITS: Limits = Limits { per_window: 40, window: Duration::from_secs(1), at_once: 16 };

/// A client for pictures: the public internet only, with a budget of its
/// own.
pub fn picture_client(context: Context) -> Result<OutsideClient, OutsideError> {
    let budget = Budget::new(context.clone(), PICTURE_LIMITS);
    OutsideClient::new(context, Reach::Public, budget, Redactor::default())
}

impl Fetcher {
    pub fn new(catalog: Catalog, blobs: Blobs, http: OutsideClient) -> Arc<Self> {
        Arc::new(Self { catalog, blobs, http, announcer: Announcer::default(), down_until: Default::default() })
    }

    /// Counts a server's failures for now in a row: at
    /// [`OUTAGE_IN_A_ROW`] it's taken as down, for [`OUTAGE_WAIT`]. A
    /// picture kept starts the count again. An address with no server
    /// isn't counted.
    fn count_outage(
        &self,
        host: &str,
        outcome: &Outcome,
        in_a_row: &mut HashMap<String, usize>,
        down: &mut HashSet<String>,
    ) {
        if host.is_empty() {
            return;
        }
        match outcome {
            Outcome::Failed(Failure { for_good: false, store: false, .. }) => {
                let failed = in_a_row.entry(host.to_owned()).or_default();
                *failed += 1;
                if *failed >= OUTAGE_IN_A_ROW && down.insert(host.to_owned()) {
                    tracing::warn!(%host, "a picture server is taken as down for half an hour");
                    self.down_until
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(host.to_owned(), self.http.context().clock().elapsed() + OUTAGE_WAIT);
                }
            }
            Outcome::Kept { .. } => {
                in_a_row.remove(host);
            }
            _ => {}
        }
    }

    /// The servers taken as down that still are; those whose time is up
    /// are tried again.
    fn still_down(&self) -> HashSet<String> {
        let now = self.http.context().clock().elapsed();
        let mut until = self.down_until.lock().unwrap_or_else(PoisonError::into_inner);
        until.retain(|_, at| *at > now);
        until.keys().cloned().collect()
    }

    /// How long until the first server taken as down is tried again, at
    /// least [`HELD_AT_LEAST`]: what a run that found every server it
    /// needed down waits.
    pub fn held_for(&self) -> Duration {
        let now = self.http.context().clock().elapsed();
        let until = self.down_until.lock().unwrap_or_else(PoisonError::into_inner);
        let first = until.values().filter(|at| **at > now).map(|at| at.saturating_sub(now)).min();
        // None still down: what was passed over is due now.
        first.unwrap_or(HELD_AT_LEAST).max(HELD_AT_LEAST)
    }

    /// Each run that fetched works' pictures, from now on.
    pub fn changes(&self) -> tokio::sync::mpsc::UnboundedReceiver<WorksChange> {
        self.announcer.listen()
    }

    /// The schedule that looks for pictures to fetch.
    pub fn schedule() -> Schedule {
        Schedule {
            name: FETCH.to_owned(),
            every: FETCH_EVERY,
            kind: FETCH,
            subject: String::new(),
            class: Class::Upkeep,
            check: true,
        }
    }

    /// Fetches every chosen picture not fetched yet, then every person's
    /// photo.
    pub async fn fetch_all(&self, stop: impl Fn() -> bool) -> Result<Fetched, FetchError> {
        // Logos kept without a tone first: a provider's found dark makes
        // way for the next of its tier, fetched below (catalog.md#artwork).
        // One that can't be read now waits for the next run, and pictures
        // are fetched all the same.
        let mut toned = crate::tone::Toned::default();
        if let Err(err) = crate::tone::read_kept(&self.catalog, &self.blobs, &stop, &mut toned).await {
            tracing::warn!("logos' tones can't be read now: {err}");
        }
        self.announce(toned.works.into_iter().map(ArtworkOwner::Work).collect()).await;
        let mut fetched = Fetched { toned: toned.logos, ..Fetched::default() };
        // Works' pictures this run tried and left, or passed over.
        let mut left = Vec::new();
        loop {
            let mut owners = HashSet::new();
            let works = self.fetch_works(&stop, &mut fetched, &mut owners, &mut left).await;
            // Pages showing works without their pictures refresh, though the
            // run ended early; people's photos aren't on those pages.
            self.announce(owners).await;
            let full = works?;
            if fetched.stopped || fetched.slowed {
                return Ok(fetched);
            }
            // People's photos come from the same servers: a down one's are
            // passed over too. Works' pictures recorded meanwhile (by
            // matching still going on) come first, unless the run has
            // tried as many as it may.
            let works_first = (!full).then_some(left.as_slice());
            if !self.fetch_photos(&stop, &mut fetched, works_first).await? {
                break;
            }
        }
        // What waits on servers down now, read or not: a run that did
        // nothing else waits for them (catalog.md#artwork).
        let down: Vec<String> = self.still_down().into_iter().collect();
        if !down.is_empty() {
            let waiting = self.catalog.artwork_waiting_on(&down).await? + self.catalog.photos_waiting_on(&down).await?;
            fetched.down = usize::try_from(waiting).unwrap_or(usize::MAX);
        }
        Ok(fetched)
    }

    /// Fetches the picture at `url` into the blob store now: its hash, width
    /// and height, or why it couldn't be.
    pub async fn fetch_now(&self, url: &str) -> Result<(String, u32, u32), String> {
        match self.fetch(url).await {
            Outcome::Kept { hash, width, height, .. } => Ok((hash, width, height)),
            Outcome::Failed(failure) => Err(failure.why),
            Outcome::Later | Outcome::Skipped | Outcome::Down => Err("the server asked to slow down".into()),
        }
    }

    /// People's photos; with `works_first`, those works' pictures this
    /// run left, only until others are waiting: `true` then, for them to
    /// be fetched first.
    async fn fetch_photos(
        &self,
        stop: &impl Fn() -> bool,
        fetched: &mut Fetched,
        works_first: Option<&[Uuid]>,
    ) -> Result<bool, FetchError> {
        let mut after = None;
        let mut down = self.still_down();
        let mut in_a_row: HashMap<String, usize> = HashMap::new();
        loop {
            if stop() {
                fetched.stopped = true;
                return Ok(false);
            }
            let past: Vec<String> = down.iter().cloned().collect();
            let page = self.catalog.photos_to_fetch_past(after, &past, PAGE).await?;
            let Some(last) = page.last() else {
                return Ok(false);
            };
            after = Some(last.person);
            let page = &page;
            let down_now = &down;
            let full = &AtomicBool::new(false);
            let outcomes: Vec<(usize, Outcome)> = stream::iter(0..page.len())
                .map(|n| async move {
                    let outcome = match page.get(n) {
                        Some(_) if full.load(Ordering::Relaxed) => Outcome::Skipped,
                        Some(photo) if down_now.contains(&host_of(&photo.url)) => Outcome::Down,
                        Some(photo) => self.fetch(&photo.url).await,
                        None => Outcome::Skipped,
                    };
                    if let Outcome::Failed(Failure { store: true, .. }) = outcome {
                        full.store(true, Ordering::Relaxed);
                    }
                    (n, outcome)
                })
                .buffer_unordered(AT_ONCE)
                .collect()
                .await;
            let mut store = None;
            for (n, outcome) in outcomes {
                let Some(photo) = page.get(n) else { continue };
                if let Outcome::Failed(Failure { why, store: true, .. }) = &outcome {
                    store = store.or_else(|| Some(why.clone()));
                }
                self.count_outage(&host_of(&photo.url), &outcome, &mut in_a_row, &mut down);
                if matches!(outcome, Outcome::Down) {
                    fetched.down += 1;
                    continue;
                }
                self.write_photo(photo, outcome, fetched).await?;
            }
            if let Some(why) = store {
                tracing::warn!("photos can't be fetched until the blob store can be written: {why}");
                return Err(FetchError::Blobs(why));
            }
            if fetched.slowed {
                return Ok(false);
            }
            let past: Vec<String> = down.iter().cloned().collect();
            if let Some(left) = works_first
                && !self.catalog.artwork_to_fetch_past(left, &past, 1).await?.is_empty()
            {
                return Ok(true);
            }
        }
    }

    async fn write_photo(
        &self,
        photo: &PhotoToFetch,
        outcome: Outcome,
        fetched: &mut Fetched,
    ) -> Result<(), CatalogError> {
        match outcome {
            Outcome::Kept { hash, .. } => {
                if self.catalog.photo_fetched(photo, &hash).await? {
                    fetched.fetched += 1;
                } else {
                    fetched.stale += 1;
                }
            }
            Outcome::Failed(failure) => {
                tracing::debug!(person = %photo.person, "a photo can't be fetched: {}", failure.why);
                if self.catalog.photo_later(photo, failure.for_good).await? > 0 {
                    fetched.failed += 1;
                } else {
                    fetched.stale += 1;
                }
            }
            Outcome::Later => fetched.slowed = true,
            Outcome::Skipped | Outcome::Down => {}
        }
        Ok(())
    }

    /// Tells of the pictures fetched: the libraries holding a work that
    /// has one now, in one change, and whether a work in none has; and
    /// each box set; so only those who see them refresh, once.
    async fn announce(&self, owners: HashSet<ArtworkOwner>) {
        if owners.is_empty() {
            return;
        }
        let mut works = Vec::new();
        for owner in owners {
            match owner {
                ArtworkOwner::Work(work) => works.push(work),
                ArtworkOwner::BoxSet(set) => self.announcer.send(WorksChange::BoxSet(set)),
            }
        }
        if works.is_empty() {
            return;
        }
        match self.catalog.libraries_holding(&works).await {
            Ok(holding) => self
                .announcer
                .send(WorksChange::Pictures { libraries: holding.libraries, elsewhere: holding.elsewhere }),
            // The pictures are kept; pages show them as they're next read.
            Err(err) => tracing::warn!("the libraries of the pictures fetched can't be read: {err}"),
        }
    }

    async fn fetch_works(
        &self,
        stop: &impl Fn() -> bool,
        fetched: &mut Fetched,
        owners: &mut HashSet<ArtworkOwner>,
        left: &mut Vec<Uuid>,
    ) -> Result<bool, FetchError> {
        // The list is read from the top whenever what was read runs out
        // (catalog.md#artwork): what was fetched leaves the list, and what
        // wasn't (it failed, or changed meanwhile) isn't read again this
        // run; what waits a week leaves the list by its wait. So posters
        // recorded while the run goes on come ahead of the stills it has
        // left.
        let mut tried = Vec::new();
        // Each server's failures for now in a row, and those taken as down.
        let mut in_a_row: HashMap<String, usize> = HashMap::new();
        let mut down: HashSet<String> = self.still_down();
        // Read past: tried and left, or passed over.
        let mut passed = Vec::new();
        // Read and waiting their turn, in order; and being fetched, each
        // by a task of its own, so downloads go on while what came of
        // others is written.
        let mut ahead: VecDeque<ToFetch> = VecDeque::new();
        let mut fetching = tokio::task::JoinSet::new();
        let mut in_flight: HashSet<Uuid> = HashSet::new();
        // No more are started: those being fetched are written, then the
        // run ends.
        let mut ending = false;
        // Why the run ends in failure, once those being fetched are written.
        let mut failure: Option<FetchError> = None;
        // Pictures to fetch before the list is read again, after it was
        // found short: not after each one.
        let mut short_for: usize = 0;
        let mut told_at: Option<Duration> = None;
        // The posters Home and library pages show first come ahead of the
        // rest of the first tier, until none is left of them this run.
        let mut shown_first = true;
        let clock = self.http.context().clock();
        loop {
            // As many are fetched at once as the budget lets, each started
            // as another ends: one slow picture doesn't hold up the rest.
            while !ending && fetching.len() < AT_ONCE {
                if stop() {
                    fetched.stopped = true;
                    ending = true;
                    break;
                }
                if ahead.is_empty() {
                    if short_for > 0 {
                        break;
                    }
                    let except: Vec<_> = left.iter().chain(&tried).chain(&passed).chain(&in_flight).copied().collect();
                    // Down servers' pictures aren't read at all: they'd
                    // stand in front of the others', page after page.
                    let past: Vec<String> = down.iter().cloned().collect();
                    // The cheap read goes first: the shown-first one only
                    // runs while a first-tier poster waits.
                    let read = match self.catalog.artwork_to_fetch_past(&except, &past, PAGE).await {
                        Ok(page) => {
                            let short = page.len() < PAGE as usize;
                            let top = page.first().is_some_and(|p| p.kind == "poster" || p.kind == "square");
                            shown_first &= top;
                            if shown_first {
                                match self.catalog.artwork_shown_first_past(&except, &past, PAGE).await {
                                    // Read again as soon as these are under way.
                                    Ok(first) if !first.is_empty() => Ok((first, false)),
                                    Ok(_) => {
                                        shown_first = false;
                                        Ok((page, short))
                                    }
                                    Err(err) => Err(err),
                                }
                            } else {
                                Ok((page, short))
                            }
                        }
                        Err(err) => Err(err),
                    };
                    match read {
                        Ok((page, short)) => {
                            short_for = if short { READ_AGAIN_AFTER } else { 0 };
                            ahead.extend(page);
                        }
                        Err(err) => {
                            failure = Some(err.into());
                            ending = true;
                            break;
                        }
                    }
                }
                let Some(picture) = ahead.pop_front() else { break };
                let host = host_of(&picture.url);
                if down.contains(&host) {
                    fetched.down += 1;
                    passed.push(picture.id);
                    continue;
                }
                in_flight.insert(picture.id);
                let (http, blobs) = (self.http.clone(), self.blobs.clone());
                fetching.spawn(async move {
                    let mut outcome = fetch_into(&http, &blobs, &picture.url).await;
                    if let Outcome::Kept { hash, width, height, tone } = &mut outcome {
                        if CARD_KINDS.contains(&picture.kind.as_str()) {
                            blobs.prepare(hash, *width, *height, crate::resize::CARD_WIDTHS);
                        }
                        // A logo's tone is read as it's kept; one that can't
                        // be now is read by a later run.
                        if picture.kind == "logo" {
                            *tone = crate::tone::read(&blobs, hash).await;
                        }
                    }
                    (picture, host, outcome)
                });
            }
            // Nothing being fetched, and nothing more to: the run is done.
            // What's recorded meanwhile queues it again.
            if fetching.is_empty() {
                break;
            }
            // Those held back are told of when their time comes, though no
            // other picture comes meanwhile.
            let tell_in = match told_at {
                Some(at) if !owners.is_empty() => TELL_EVERY.saturating_sub(clock.elapsed().saturating_sub(at)),
                _ => Duration::MAX,
            };
            let done = tokio::select! {
                done = fetching.join_next() => done,
                () = tokio::time::sleep(tell_in), if tell_in != Duration::MAX => {
                    told_at = Some(clock.elapsed());
                    self.announce(std::mem::take(owners)).await;
                    continue;
                }
            };
            let (picture, host, outcome) = match done {
                Some(Ok(done)) => done,
                Some(Err(err)) => {
                    // It panicked: the picture is left for the next run.
                    tracing::warn!("a picture's fetch ended unexpectedly: {err}");
                    continue;
                }
                None => continue,
            };
            in_flight.remove(&picture.id);
            short_for = short_for.saturating_sub(1);
            // Once the blob store can't take one, no more are fetched;
            // those being fetched are written, so they aren't fetched again.
            if let Outcome::Failed(Failure { why, store: true, .. }) = &outcome
                && failure.is_none()
            {
                tracing::warn!("pictures can't be fetched until the blob store can be written: {why}");
                failure = Some(FetchError::Blobs(why.clone()));
                ending = true;
            }
            self.count_outage(&host, &outcome, &mut in_a_row, &mut down);
            match self.write(&picture, outcome, fetched, owners).await {
                Ok(true) => tried.push(picture.id),
                Ok(false) => {}
                // Those being fetched are still written, if they can be.
                Err(err) => {
                    failure.get_or_insert(err.into());
                    ending = true;
                }
            }
            if fetched.slowed || tried.len() >= TRIED_AT_MOST || passed.len() >= PASSED_AT_MOST {
                ending = true;
            }
            // Pages showing them refresh as they come, not only at the
            // run's end, and at most every so often.
            let now = clock.elapsed();
            if !owners.is_empty() && told_at.is_none_or(|at| now.saturating_sub(at) >= TELL_EVERY) {
                told_at = Some(now);
                self.announce(std::mem::take(owners)).await;
            }
        }
        let full = tried.len() >= TRIED_AT_MOST || passed.len() >= PASSED_AT_MOST;
        // A picture whose fetch ended unexpectedly is still in flight.
        left.extend(tried.iter().chain(&passed).chain(&in_flight));
        failure.map_or(Ok(full), Err)
    }

    /// Fetches the picture at `url` into the blob store.
    async fn fetch(&self, url: &str) -> Outcome {
        fetch_into(&self.http, &self.blobs, url).await
    }

    /// Writes what became of `picture`: `true` when it was tried and not
    /// recorded as fetched, and could come back during the run (it failed
    /// for now, or its row changed meanwhile). Its owner joins `owners`,
    /// those whose pages are told, when what it shows changed.
    async fn write(
        &self,
        picture: &ToFetch,
        outcome: Outcome,
        fetched: &mut Fetched,
        owners: &mut HashSet<ArtworkOwner>,
    ) -> Result<bool, CatalogError> {
        match outcome {
            Outcome::Kept { hash, width, height, tone } => {
                let tone = tone.map(crate::tone::Tone::as_str);
                if self.catalog.artwork_fetched(picture, &hash, Some(width), Some(height), tone).await? {
                    fetched.fetched += 1;
                    owners.insert(picture.owner);
                    return Ok(false);
                }
                fetched.stale += 1;
            }
            Outcome::Failed(failure) => {
                tracing::debug!(owner = %picture.owner, kind = picture.kind, "a picture can't be fetched: {}", failure.why);
                let later = self.catalog.fetch_later(picture, &failure.why, failure.for_good).await?;
                if later.shown_changed {
                    owners.insert(picture.owner);
                }
                if later.tries > 0 {
                    fetched.failed += 1;
                    return Ok(!failure.for_good);
                }
                fetched.stale += 1;
            }
            Outcome::Later => {
                fetched.slowed = true;
                return Ok(false);
            }
            Outcome::Skipped | Outcome::Down => return Ok(false),
        }
        Ok(true)
    }
}

/// The server a picture's address names, as down servers are known by.
fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default()
}

/// Fetches the picture at `url` into `blobs`.
async fn fetch_into(http: &OutsideClient, blobs: &Blobs, url: &str) -> Outcome {
    if http.budget().degraded().is_some() {
        return Outcome::Later;
    }
    let Ok(url) = url::Url::parse(url) else {
        return Outcome::Failed(Failure::for_good("its address can't be read"));
    };
    let call = Call::get(url).timeout(PICTURE_TIMEOUT).at_most(PICTURE_AT_MOST);
    let answer = match tokio::time::timeout(PICTURE_WAITS_AT_MOST, http.send(call)).await {
        // Waiting on a server that asked to slow down isn't a try.
        Err(_) if http.budget().degraded().is_some() => return Outcome::Later,
        Err(_) => return Outcome::Failed(Failure::now("it took more than two minutes, waiting its turn included")),
        Ok(Ok(answer)) => answer,
        // A name that isn't public may be one the local network answers
        // for while the internet is down: tried again, as a redirect
        // loop is, waiting longer each time. An address that isn't
        // public (given, or redirected to) never will be.
        Ok(Err(err @ OutsideError::Forbidden { .. })) if !is_address(&err) => {
            return Outcome::Failed(Failure::now(err.to_string()));
        }
        Ok(Err(
            err @ (OutsideError::TimedOut { .. } | OutsideError::Failed { .. } | OutsideError::TooManyRedirects { .. }),
        )) => return Outcome::Failed(Failure::now(err.to_string())),
        Ok(Err(err)) => return Outcome::Failed(Failure::for_good(err.to_string())),
    };
    let status = answer.status;
    if !status.is_success() {
        let why = format!("the server answered {}", status.as_u16());
        let soon = status.is_server_error()
            || status == StatusCode::TOO_MANY_REQUESTS
            || status == StatusCode::REQUEST_TIMEOUT;
        return Outcome::Failed(if soon { Failure::now(why) } else { Failure::for_good(why) });
    }
    // Its headers read off the async threads: the EXIF's reader copies it.
    let body = answer.body;
    let Ok((body, seen)) = tokio::task::spawn_blocking(move || {
        let seen = crate::resize::seen(&body);
        (body, seen)
    })
    .await
    else {
        return Outcome::Failed(Failure::now("its size couldn't be read"));
    };
    let Some((_, width, height)) = seen else {
        return Outcome::Failed(Failure::for_good("it isn't a JPEG, PNG, WebP or GIF that can be read"));
    };
    match blobs.put(body).await {
        Ok(hash) => Outcome::Kept { hash, width, height, tone: None },
        Err(err) => Outcome::Failed(Failure {
            why: format!("the blob store can't be written: {err}"),
            for_good: false,
            store: true,
        }),
    }
}

/// Fetches the picture at `url` into `blobs`, as the [`FETCH`] job does:
/// from the public internet only, kept only if it's a picture. Its hash, or
/// why it couldn't be.
pub async fn keep_picture(http: &OutsideClient, blobs: &Blobs, url: &str) -> Result<String, String> {
    match fetch_into(http, blobs, url).await {
        Outcome::Kept { hash, .. } => Ok(hash),
        Outcome::Failed(failure) => Err(failure.why),
        Outcome::Later | Outcome::Skipped | Outcome::Down => Err("the picture's server asked to slow down".to_owned()),
    }
}

/// Whether `err` refused an address, rather than a name that gave one.
fn is_address(err: &OutsideError) -> bool {
    match err {
        OutsideError::Forbidden { host } => host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok(),
        _ => false,
    }
}

/// Queues fetching pictures: after matching found works.
pub async fn queue(jobs: &jobs::Jobs, class: Class) -> Result<(), db::DbError> {
    jobs.queue(FETCH, "", class, class == Class::Waiting).await
}

impl Handler for Fetcher {
    fn kind(&self) -> &'static str {
        FETCH
    }

    /// One run at a time, so two never fetch the same pictures.
    fn claims(&self, _subject: &str) -> Vec<Claim> {
        vec![Claim::new(FETCH, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let fetched = match self.fetch_all(|| job.should_stop()).await {
                Ok(fetched) => fetched,
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            job.done(fetched.fetched as u64);
            job.failed(fetched.failed as u64);
            if fetched.fetched + fetched.failed + fetched.toned == 0 && !fetched.stopped && fetched.down == 0 {
                job.nothing_to_do();
            }
            if fetched.fetched + fetched.failed > 0 {
                tracing::info!(
                    fetched = fetched.fetched,
                    failed = fetched.failed,
                    stale = fetched.stale,
                    "pictures were fetched"
                );
            }
            if fetched.toned > 0 {
                tracing::info!(toned = fetched.toned, "logos kept had their tone read");
            }
            if fetched.stopped {
                // Nothing to go on from: what was fetched is out of the
                // way of the next run.
                job.checkpoint(b"").await?;
                return Ok(Done::Stopped);
            }
            if fetched.down > 0 {
                // Fetched and failed say what it did; the rest wait for
                // their servers. With nothing else to do, so does the job.
                job.skipped(fetched.down as u64);
                if fetched.fetched + fetched.failed == 0 {
                    job.waiting_for("sources");
                    return Ok(Done::Held(self.held_for()));
                }
            }
            Ok(Done::Finished)
        })
    }
}
