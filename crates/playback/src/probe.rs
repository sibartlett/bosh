//! Probing files (scanning.md#reading-a-file): the transcoder reads each
//! scanned file's streams, and the catalog keeps what it found
//! (catalog.md#files): the probe whole, the summary listings use, the
//! file's tracks and its copies' durations.
//!
//! The job finds its files by asking the catalog for those with no probe,
//! or an older prober's, rather than being handed them by the scan: a
//! location's is queued as a scan puts files in copies, and every minute
//! the locations with files to probe are, so files a scan adds are probed
//! soon after. A location's job goes through them in the order
//! (scanning.md#the-order), what Home shows first first, a few at once,
//! and holds the storage they're on as scans and seek previews do, so a
//! hard disk isn't read for a scan and a probe at once. Location jobs run
//! one at a time. A file whose title someone opened is probed at once, on
//! its own (scanning.md#reading-a-file). A file that can't be probed now
//! (gone, a share asleep) is tried again later, waiting longer each time,
//! so it never holds up the rest.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use catalog::{
    Catalog, CatalogError, MediaSummary, PROBE_AT_MOST, ProbeFailure, Probed, RankCursor, ToProbe, Track, TrackKind,
};
use futures_util::StreamExt;
use integrations::Connections;
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Jobs, Retried, Schedule, StorageClaims};
use sources_api::{Locator, SourceError};
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::transcoder::{Transcoder, TranscoderError, Transcoders, Unlocated};

/// The job that probes files; its subject is a location's id,
/// `{location}/{file}` for one file whose title someone opened
/// ([`file_subject`]), or [`EVERY_LOCATION`].
pub const PROBE: &str = "playback.probe";
/// The subject of a probe job that queues every location with files to
/// probe.
pub const EVERY_LOCATION: &str = "all";
/// What a job probing one opened file holds instead of [`PROBE`] and the
/// storage: it reads one file's header beside whatever runs.
const PROBE_OPENED: &str = "playback.probe.opened";
/// The scan's job (`scan::SCAN_LOCATION`, a crate this one doesn't
/// depend on): a location's pass gives way to one waiting for its disk.
const SCAN_LOCATION: &str = "scan.location";
/// The turn location jobs whose storage isn't known take, apart from
/// [`PROBE`]'s so the job queueing every location isn't held by them.
const PROBE_UNKNOWN: &str = "playback.probe.unknown";
/// How soon a pass that gave way to its location's scan goes on, at its
/// class; the scan's end hurries it sooner.
const AFTER_SCAN: Duration = Duration::from_secs(60);
/// How often every location is looked through for files to probe: files a
/// scan adds after its location's probe job finished wait no longer than
/// this. Looking costs one indexed query a location.
pub const PROBE_EVERY: Duration = Duration::from_secs(60);
/// Files read from the catalog at a time.
const PAGE: u32 = 64;
/// Transcoder errors in a row (not about a file) that end a pass: the
/// transcoder is in trouble, not the files.
const TROUBLE_IN_A_ROW: u32 = 3;
/// Files a pass probes at once, at least and at most: FFprobe reads a
/// file's header and a little more, a few seeks, which a disk array
/// serves side by side; past these, it's the processor's work that grows.
const AT_ONCE_LEAST: usize = 2;
const AT_ONCE_MOST: usize = 4;

/// Probes files, and runs [`PROBE`] jobs.
pub struct Prober {
    catalog: Catalog,
    connections: Connections,
    transcoders: Transcoders,
    /// The catalog's change counter when copies' durations were last
    /// brought up to date.
    recounted: Mutex<Option<i64>>,
    /// What a location's job holds of its storage, once it's known.
    storage: OnceLock<StorageClaims>,
    /// Files probed at once.
    at_once: usize,
}

/// What a probe job is for, by its subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Subject {
    Every,
    Location(Uuid),
    /// One file, as its title was opened.
    File {
        location: Uuid,
        file: Uuid,
    },
}

impl Subject {
    fn parse(subject: &str) -> Option<Self> {
        if subject == EVERY_LOCATION {
            return Some(Self::Every);
        }
        match subject.split_once('/') {
            Some((location, file)) => Some(Self::File { location: location.parse().ok()?, file: file.parse().ok()? }),
            None => subject.parse().ok().map(Self::Location),
        }
    }
}

/// The subject of a job probing `file`, in `location`, at once.
pub fn file_subject(location: Uuid, file: Uuid) -> String {
    format!("{location}/{file}")
}

/// What reading a file came to, before it's written.
enum Read {
    Probed(Box<Result<(MediaInfo, Bytes), TranscoderError>>),
    NotNow,
    ProxyOnly,
}

/// A pass's state besides what it reports.
#[derive(Default)]
struct Pass {
    run: ProbeRun,
    /// Transcoder errors in a row.
    trouble: u32,
}

/// What a pass over a location did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProbeRun {
    /// Files probed and kept.
    pub probed: usize,
    /// Files the transcoder can't read, recorded so.
    pub failed: usize,
    /// Files left for later: gone, changed meanwhile, or not readable now.
    /// Files still waiting from an earlier pass aren't counted.
    pub skipped: usize,
    /// It stopped early, as asked.
    pub stopped: bool,
    /// It stopped early for a scan of its location waiting for the disk.
    pub gave_way: bool,
    /// The files probed, and those that failed with why (as its code), in
    /// order: [`jobs::DONE_KEPT`] and [`jobs::FAILED_KEPT`] at most.
    pub probed_files: Vec<Uuid>,
    pub failed_files: Vec<(Uuid, &'static str)>,
}

/// Why a pass stopped before its end.
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error("the transcoder isn't running")]
    NoTranscoder,
    #[error("the transcoder can't probe: it found no FFprobe")]
    NoFfprobe,
    #[error(transparent)]
    Transcoder(#[from] TranscoderError),
}

impl Prober {
    pub fn new(catalog: Catalog, connections: Connections, transcoders: Transcoders) -> Arc<Self> {
        // Half the processors, as the transcoder's FFprobe works beside
        // what plays.
        let threads = std::thread::available_parallelism().map_or(AT_ONCE_LEAST, std::num::NonZeroUsize::get);
        let at_once = (threads / 2).clamp(AT_ONCE_LEAST, AT_ONCE_MOST);
        Arc::new(Self {
            catalog,
            connections,
            transcoders,
            recounted: Mutex::default(),
            storage: OnceLock::new(),
            at_once,
        })
    }

    /// What a location's job holds of the storage its files are on, as
    /// its scans and seek previews do (scanning.md#reading-a-file).
    /// Without it, a job holds only its turn.
    pub fn set_storage(&self, storage: StorageClaims) {
        let _ = self.storage.set(storage);
    }

    /// Probes the one file `file`, whether or not it waits to be tried
    /// again: nothing when it has a probe by now.
    pub async fn probe_file_now(&self, file: Uuid) -> Result<ProbeRun, ProbeError> {
        let transcoder = self.transcoders.current().ok_or(ProbeError::NoTranscoder)?;
        if !transcoder.can_probe() {
            return Err(ProbeError::NoFfprobe);
        }
        let version = transcoder.probe_version();
        let mut pass = Pass::default();
        if let Some(found) = self.catalog.file_to_probe(file, version).await? {
            let read = self.read(&transcoder, &found).await;
            self.record(&found, read, version, &mut pass).await?;
        }
        Ok(pass.run)
    }

    /// The schedule that looks through every location for files to probe.
    pub fn schedule() -> Schedule {
        Schedule {
            name: PROBE.to_owned(),
            every: PROBE_EVERY,
            kind: PROBE,
            subject: EVERY_LOCATION.to_owned(),
            class: Class::Upkeep,
            check: true,
        }
    }

    /// Probes the files of `location` (every location with files to probe
    /// when `None`) that have no probe, or an older prober's. `stop` says
    /// when to stop early.
    pub async fn probe(&self, location: Option<Uuid>, stop: impl Fn() -> bool) -> Result<ProbeRun, ProbeError> {
        self.probe_giving_way(location, None, stop).await
    }

    /// [`Prober::probe`], as `job`: a location's pass gives way to a scan
    /// of it waiting, between pages.
    async fn probe_giving_way(
        &self,
        location: Option<Uuid>,
        job: Option<&JobCx>,
        stop: impl Fn() -> bool,
    ) -> Result<ProbeRun, ProbeError> {
        let transcoder = self.transcoders.current().ok_or(ProbeError::NoTranscoder)?;
        if !transcoder.can_probe() {
            return Err(ProbeError::NoFfprobe);
        }
        let version = transcoder.probe_version();
        let locations = match location {
            Some(location) => vec![location],
            None => self.catalog.locations_to_probe(version).await?,
        };
        let mut pass = Pass::default();
        for location in locations {
            self.probe_location(&transcoder, location, version, job, &stop, &mut pass).await?;
            if pass.run.stopped || pass.run.gave_way {
                break;
            }
        }
        Ok(pass.run)
    }

    /// Brings copies' durations up to date where anything changed since
    /// the last time: every copy the first time
    /// ([`Catalog::recount_copy_durations`]).
    pub async fn recount_durations(&self) -> Result<u64, CatalogError> {
        // Read before: a change made while it recounts is looked at next
        // time, never taken as seen.
        let seen = self.catalog.changes_seen().await?;
        let last = *self.recounted.lock().unwrap_or_else(PoisonError::into_inner);
        if last == Some(seen) {
            return Ok(0);
        }
        let changed = self.catalog.recount_copy_durations(last).await?;
        *self.recounted.lock().unwrap_or_else(PoisonError::into_inner) = Some(seen);
        Ok(changed)
    }

    /// One pass over a location's files, in the order
    /// (scanning.md#the-order), a few at once, each written in turn. Files
    /// a scan adds meanwhile are in it too, where the order puts them past
    /// where it's got; ones before, the next pass.
    async fn probe_location(
        &self,
        transcoder: &Transcoder,
        location: Uuid,
        version: u32,
        job: Option<&JobCx>,
        stop: &impl Fn() -> bool,
        pass: &mut Pass,
    ) -> Result<(), ProbeError> {
        // Files left for later are passed over, by their place in the
        // order, so each is tried once a pass.
        let mut after: Option<RankCursor> = None;
        let subject = [location.to_string()];
        loop {
            if stop() {
                pass.run.stopped = true;
                return Ok(());
            }
            // A scan of the location, as urgent as this or more, waits for
            // the disk this holds: it goes first, as what it finds is newer
            // than what's left here. One less urgent waits: this outranks
            // it, and may have stopped it to run.
            if let Some(job) = job
                && job.jobs().waiting(SCAN_LOCATION, &subject, job.class()).await.is_ok_and(|due| !due.is_empty())
            {
                pass.run.gave_way = true;
                return Ok(());
            }
            let files = self.catalog.files_to_probe_by_rank(location, version, after.as_ref(), PAGE).await?;
            let Some((_, last)) = files.last() else { return Ok(()) };
            after = Some(last.clone());
            // By index, not reference: a closure over a reference isn't
            // general enough for the job's `Send` future.
            let (page, prober) = (&files, self);
            let mut reads = futures_util::stream::iter(0..files.len())
                .map(|n| async move {
                    match page.get(n) {
                        Some((file, _)) => Some((n, prober.read(transcoder, file).await)),
                        None => None,
                    }
                })
                .buffered(self.at_once);
            while let Some(read) = reads.next().await {
                let Some((n, read)) = read else { continue };
                let Some((file, _)) = files.get(n) else { continue };
                self.record(file, read, version, pass).await?;
                // What's read meanwhile is let go: the next pass reads it.
                if stop() {
                    pass.run.stopped = true;
                    return Ok(());
                }
            }
        }
    }

    /// Asks the transcoder to read `file`: nothing is written yet.
    async fn read(&self, transcoder: &Transcoder, file: &ToProbe) -> Read {
        match self.input(file).await {
            Input::At(input) => Read::Probed(Box::new(transcoder.probe(&input).await)),
            Input::NotNow => Read::NotNow,
            Input::ProxyOnly => Read::ProxyOnly,
        }
    }

    /// Writes what reading `file` came to.
    async fn record(&self, file: &ToProbe, read: Read, version: u32, pass: &mut Pass) -> Result<(), ProbeError> {
        let probed = match read {
            Read::Probed(probed) => *probed,
            Read::NotNow => return self.later(file, "it can't be located for the transcoder now", pass).await,
            // Nothing to wait for: it's probed once the proxy comes.
            Read::ProxyOnly => {
                pass.run.skipped += 1;
                return Ok(());
            }
        };
        match probed {
            Ok((info, body)) => {
                pass.trouble = 0;
                if body.len() > PROBE_AT_MOST {
                    let said = format!("its probe is {} bytes, more than the {PROBE_AT_MOST} kept", body.len());
                    return self.failed(file, version, ProbeFailure::TooLong, &said, pass).await;
                }
                let probed =
                    Probed { probe: String::from_utf8_lossy(&body).into_owned(), version, media: summary(&info) };
                if self.catalog.probed(file, &probed).await? {
                    pass.run.probed += 1;
                    if pass.run.probed_files.len() < jobs::DONE_KEPT {
                        pass.run.probed_files.push(file.id);
                    }
                } else {
                    pass.run.skipped += 1;
                }
                Ok(())
            }
            // FFprobe can't read it: not media, or broken. Trying again
            // finds the same, until it changes or a scan is asked for.
            Err(err @ TranscoderError::Refused { status: 400 | 500, .. }) if is_rejection(&err) => {
                pass.trouble = 0;
                // FFprobe's own words, or the transcoder's when it refused.
                let why = if err.code() == Some("ffmpeg_failed") {
                    ProbeFailure::Rejected
                } else {
                    ProbeFailure::TranscoderRefused
                };
                self.failed(file, version, why, &rejection(&err), pass).await
            }
            // An answer that isn't a probe: the same again next time.
            Err(err @ TranscoderError::Unreadable(_)) => {
                pass.trouble = 0;
                self.failed(file, version, ProbeFailure::AnswerUnreadable, &err.to_string(), pass).await
            }
            // Gone since the scan (it notices), or a share asleep, a probe
            // that timed out: tried again later.
            Err(TranscoderError::Refused { status: 404 | 500 | 504, code, message }) => {
                pass.trouble = 0;
                self.later(file, &format!("{code}: {message}"), pass).await
            }
            // The transcoder in trouble (it went, it's busy, or this file
            // upset it): the file waits, and a few in a row end the pass,
            // for the job to try again later.
            Err(err) => {
                pass.trouble += 1;
                // Put off first, so a file that brings the transcoder down
                // isn't the first asked about when it's back; the
                // transcoder's trouble is what's reported, not this.
                if let Err(put_off) = self.later(file, &err.to_string(), pass).await {
                    tracing::warn!(file = %file.id, "a file can't be put off: {put_off}");
                }
                if pass.trouble >= TROUBLE_IN_A_ROW || self.transcoders.current().is_none() {
                    return Err(err.into());
                }
                Ok(())
            }
        }
    }

    /// `file` can't be probed, for good: `why`, as a code the client words,
    /// and `said`, FFprobe's own words or the server's for logs.
    async fn failed(
        &self,
        file: &ToProbe,
        version: u32,
        why: ProbeFailure,
        said: &str,
        pass: &mut Pass,
    ) -> Result<(), ProbeError> {
        tracing::warn!(file = %file.id, path = %file.path, code = why.code(), "a file can't be probed: {said}");
        if self.catalog.probe_failed(file, version, why, said).await? {
            pass.run.failed += 1;
            if pass.run.failed_files.len() < jobs::FAILED_KEPT {
                pass.run.failed_files.push((file.id, why.code()));
            }
        } else {
            pass.run.skipped += 1;
        }
        Ok(())
    }

    /// A file that can't be probed now waits, longer each time
    /// ([`Catalog::probe_later`]).
    async fn later(&self, file: &ToProbe, why: &str, pass: &mut Pass) -> Result<(), ProbeError> {
        pass.run.skipped += 1;
        match self.catalog.probe_later(file).await? {
            0 => tracing::debug!(file = %file.id, "a file changed as it was probed: it's probed again next pass"),
            1 => tracing::warn!(file = %file.id, path = %file.path, "a file can't be probed now: {why}"),
            tries => tracing::debug!(file = %file.id, tries, "a file still can't be probed: {why}"),
        }
        Ok(())
    }

    /// What the transcoder is given to read the file: its path where its
    /// source has one, or an `http://` address. Not now when the file
    /// can't be located (its connection closed, the file gone); never yet
    /// when only through the read proxy, which comes with the first backend
    /// that needs it (integrations.md#locators-and-the-read-proxy).
    async fn input(&self, file: &ToProbe) -> Input {
        let locator = match crate::transcoder::locate(&self.connections, file.connection, &file.root, &file.path).await
        {
            Ok(locator) => locator,
            Err(Unlocated::Closed | Unlocated::Unusable) => return Input::NotNow,
            Err(Unlocated::Source(SourceError::NotFound | SourceError::Offline(_))) => return Input::NotNow,
            Err(Unlocated::Source(err)) => {
                tracing::warn!(file = %file.id, "a file can't be located for the transcoder: {err}");
                return Input::NotNow;
            }
        };
        match locator {
            Locator::Path(path) => path.into_os_string().into_string().map_or(Input::NotNow, Input::At),
            Locator::Url { url, .. } if url.scheme() == "http" => Input::At(url.to_string()),
            Locator::Url { .. } | Locator::Proxy => {
                tracing::debug!(file = %file.id, "a file can be read by the transcoder only through the read proxy");
                Input::ProxyOnly
            }
        }
    }
}

/// Where the transcoder reads a file from.
enum Input {
    At(String),
    /// Not now: tried again later.
    NotNow,
    /// Only through the read proxy, which isn't built yet.
    ProxyOnly,
}

/// Whether the transcoder said the file can't be read, for good.
fn is_rejection(err: &TranscoderError) -> bool {
    matches!(err.code(), Some("ffmpeg_failed" | "bad_request"))
}

/// The reason kept for a rejected file: the transcoder's message.
fn rejection(err: &TranscoderError) -> String {
    match err {
        TranscoderError::Refused { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// What the catalog keeps from a probe (catalog.md#files): the first video
/// stream's codec, size and dynamic range, and every audio and subtitle
/// track.
pub fn summary(info: &MediaInfo) -> MediaSummary {
    let video = info.video();
    MediaSummary {
        duration: info.duration_ms.filter(|ms| *ms > 0),
        container: info.container.clone(),
        video_codec: video.map(|v| v.codec.clone()),
        width: video.and_then(|v| v.width),
        height: video.and_then(|v| v.height),
        dynamic_range: video.map(|v| v.dynamic_range().as_str().to_owned()),
        dovi_profile: video.and_then(|v| v.dv_profile),
        bitrate: info.bitrate.filter(|b| *b > 0),
        tracks: info.streams.iter().filter_map(track).collect(),
    }
}

fn track(stream: &MediaStream) -> Option<Track> {
    let kind = match stream.kind {
        StreamKind::Audio => TrackKind::Audio,
        StreamKind::Subtitle => TrackKind::Subtitle,
        StreamKind::Video => return None,
    };
    Some(Track {
        stream: stream.index,
        kind,
        codec: Some(stream.codec.clone()).filter(|c| !c.is_empty()),
        language: stream.language.clone().filter(|l| !l.is_empty() && l != "und"),
        channels: stream.channels,
        forced: stream.forced,
        hearing_impaired: stream.is_hearing_impaired(),
    })
}

impl Handler for Prober {
    fn kind(&self) -> &'static str {
        PROBE
    }

    fn retries_items(&self) -> bool {
        true
    }

    /// A file that couldn't be read is read again by its location's next
    /// pass, queued at once.
    fn retry_item<'a>(&'a self, jobs: &'a Jobs, item: Uuid) -> BoxFuture<'a, Result<Retried, String>> {
        Box::pin(async move {
            match self.catalog.unprobed_reachable(item).await.map_err(|err| err.to_string())? {
                None => return Ok(Retried::Settled),
                Some(false) => return Ok(Retried::Offline),
                // With no transcoder it's in line all the same: it's read once there is one.
                Some(true) => {}
            }
            let Some(location) = self.catalog.forget_probe_failure(item).await.map_err(|err| err.to_string())? else {
                return Ok(Retried::Settled);
            };
            // The file alone, so a scan of its location isn't stopped for
            // the location's whole pass.
            jobs.queue(PROBE, &file_subject(location, item), Class::Waiting, true)
                .await
                .map_err(|err| err.to_string())?;
            Ok(Retried::Queued)
        })
    }

    fn still_failed<'a>(&'a self, items: &'a [Uuid]) -> BoxFuture<'a, Result<HashSet<Uuid>, String>> {
        Box::pin(async move { self.catalog.still_unprobed(items).await.map_err(|err| err.to_string()) })
    }

    /// A location's job holds the storage its files are on, as scans and
    /// seek previews of them do: a hard disk is read for one of them at
    /// once, and locations on other storage are probed beside it. Where
    /// storage isn't known (only the location's own), those take turns. Queueing every
    /// location holds that turn. A file whose title was opened holds
    /// neither, and goes beside them, so it never waits for a scan nor
    /// stops one.
    fn claims(&self, subject: &str) -> Vec<Claim> {
        match Subject::parse(subject) {
            Some(Subject::Location(location)) => match self.storage.get() {
                Some(storage) => {
                    let mut claims = storage(location);
                    // Only the location's own: where its files are isn't
                    // known, so it may share a disk with any other.
                    let own = format!("disk.{location}");
                    if claims.iter().all(|claim| claim.resource == own) {
                        claims.push(Claim::new(PROBE_UNKNOWN, 1));
                    }
                    claims
                }
                None => vec![Claim::new(PROBE, 1)],
            },
            Some(Subject::File { .. }) => vec![Claim::new(PROBE_OPENED, 1)],
            Some(Subject::Every) | None => vec![Claim::new(PROBE, 1)],
        }
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let probed = match Subject::parse(&job.subject) {
                Some(Subject::Every) => {
                    self.queue_locations(&job).await;
                    match self.recount_durations().await {
                        Ok(0) => {}
                        Ok(changed) => tracing::info!(changed, "copies' durations were brought up to date"),
                        Err(err) => tracing::warn!("copies' durations can't be brought up to date: {err}"),
                    }
                    return Ok(Done::Finished);
                }
                Some(Subject::Location(location)) => {
                    self.probe_giving_way(Some(location), Some(&job), || job.should_stop()).await
                }
                Some(Subject::File { file, .. }) => self.probe_file_now(file).await,
                None => return Err(JobError::give_up("the subject isn't a location's or a file's")),
            };
            let run = match probed {
                Ok(run) => run,
                // The schedule looks again when it's up: no failure to retry.
                Err(err @ (ProbeError::NoTranscoder | ProbeError::NoFfprobe)) => {
                    tracing::debug!("no files are probed: {err}");
                    return Ok(Done::Finished);
                }
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            for file in &run.probed_files {
                job.item_done(*file);
            }
            for (file, why) in &run.failed_files {
                job.item_failed(*file, why);
            }
            // Past the items kept, counted only.
            job.done(run.probed.saturating_sub(run.probed_files.len()) as u64);
            job.failed(run.failed.saturating_sub(run.failed_files.len()) as u64);
            job.skipped(run.skipped as u64);
            if run.probed + run.failed + run.skipped == 0 && !run.stopped {
                job.nothing_to_do();
            }
            if run.probed + run.failed + run.skipped > 0 {
                tracing::info!(
                    subject = %job.subject,
                    probed = run.probed,
                    failed = run.failed,
                    skipped = run.skipped,
                    "files were probed"
                );
            }
            // Files just probed are videos to make seek previews for:
            // their locations are queued now, not at the next hour.
            // An opened title's: its previews are made at once too, as
            // they couldn't be queued before it was probed, where it
            // needs them.
            let previews = match Subject::parse(&job.subject) {
                Some(Subject::File { location, file }) if run.probed > 0 => self
                    .needs_previews(file)
                    .await
                    .then(|| (crate::previews::file_subject(location, file), job.class())),
                _ if run.probed > 0 => Some((crate::previews::EVERY_LOCATION.to_owned(), Class::Upkeep)),
                _ => None,
            };
            if let Some((subject, class)) = previews
                && let Err(err) = job.queue(crate::previews::PREVIEWS, &subject, class).await
            {
                tracing::warn!("seek previews can't be queued for files just probed: {err}");
            }
            if run.gave_way {
                return Ok(Done::GaveWay(AFTER_SCAN));
            }
            if run.stopped {
                // Nothing to go on from: the next run asks the catalog
                // again, and what this one probed is kept.
                job.checkpoint(b"").await?;
                return Ok(Done::Stopped);
            }
            Ok(Done::Finished)
        })
    }
}

impl Prober {
    /// Whether `file`, just probed, needs seek previews now: a video of a
    /// library that makes them, with none made yet, and a transcoder that
    /// makes them.
    async fn needs_previews(&self, file: Uuid) -> bool {
        let Some(version) = self.transcoders.current().map(|t| t.trickplay_version()).filter(|v| *v > 0) else {
            return false;
        };
        match self.catalog.file_to_preview(file, version).await {
            Ok(found) => found.is_some(),
            Err(err) => {
                tracing::warn!(%file, "whether a file needs seek previews can't be read: {err}");
                false
            }
        }
    }

    /// Queues the job of each location with files to probe, as upkeep:
    /// one already queued keeps its class. None while there's no
    /// transcoder to probe with.
    async fn queue_locations(&self, job: &JobCx) {
        let Some(transcoder) = self.transcoders.current().filter(Transcoder::can_probe) else { return };
        let locations = match self.catalog.locations_to_probe(transcoder.probe_version()).await {
            Ok(locations) => locations,
            Err(err) => {
                tracing::warn!("the locations with files to probe can't be read: {err}");
                return;
            }
        };
        for location in locations {
            // Only those with a file ready now: one whose files all wait to
            // be tried again would take the disk from seek previews for
            // nothing, every minute.
            match self.catalog.files_to_probe_by_rank(location, transcoder.probe_version(), None, 1).await {
                Ok(ready) if ready.is_empty() => continue,
                Ok(_) => {}
                Err(err) => {
                    tracing::warn!(%location, "a location's files to probe can't be read: {err}");
                    continue;
                }
            }
            if let Err(err) = job.queue(PROBE, &location.to_string(), Class::Upkeep).await {
                tracing::warn!(%location, "a location's probe can't be queued: {err}");
            }
        }
    }
}

/// Someone opened `work` (its page, or playing it): its files with no probe
/// yet are probed at once, each on its own job, ahead of the rest
/// (scanning.md#the-order).
pub async fn opened(jobs: &Jobs, catalog: &Catalog, work: Uuid) -> Result<(), ProbeError> {
    for (location, file) in catalog.work_files_to_probe(work).await? {
        jobs.queue(PROBE, &file_subject(location, file), Class::Waiting, true)
            .await
            .map_err(|err| ProbeError::Catalog(CatalogError::Write(err)))?;
    }
    Ok(())
}

/// Queues probes of `locations`' files: with a library added or scanned,
/// at the same class as its scan.
pub async fn queue(jobs: &jobs::Jobs, locations: &[Uuid], class: Class) -> Result<(), db::DbError> {
    for location in locations {
        jobs.queue(PROBE, &location.to_string(), class, false).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use transcoder_api::DynamicRange;

    #[test]
    fn the_summary_takes_the_first_video_and_every_track() {
        let info = MediaInfo {
            container: Some("mkv".into()),
            duration_ms: Some(7_200_000),
            bitrate: Some(0),
            streams: vec![
                MediaStream {
                    index: 0,
                    kind: StreamKind::Video,
                    codec: "hevc".into(),
                    width: Some(3840),
                    height: Some(2160),
                    dynamic_range: Some(DynamicRange::DolbyVision),
                    dv_profile: Some(8),
                    ..MediaStream::default()
                },
                MediaStream {
                    index: 1,
                    kind: StreamKind::Audio,
                    codec: "truehd".into(),
                    language: Some("eng".into()),
                    channels: Some(8),
                    ..MediaStream::default()
                },
                MediaStream {
                    index: 2,
                    kind: StreamKind::Subtitle,
                    codec: "subrip".into(),
                    language: Some("und".into()),
                    title: Some("English (SDH)".into()),
                    ..MediaStream::default()
                },
                MediaStream { index: 3, kind: StreamKind::Video, codec: "mjpeg".into(), ..MediaStream::default() },
            ],
            ..MediaInfo::default()
        };
        let summary = summary(&info);
        assert_eq!(summary.duration, Some(7_200_000));
        assert_eq!(summary.bitrate, None, "a bitrate of 0 is unknown");
        assert_eq!(summary.video_codec.as_deref(), Some("hevc"));
        assert_eq!((summary.width, summary.height), (Some(3840), Some(2160)));
        assert_eq!(summary.dynamic_range.as_deref(), Some("dolby_vision"));
        assert_eq!(summary.dovi_profile, Some(8));
        assert_eq!(summary.tracks.len(), 2);
        assert_eq!(summary.tracks[0].kind, TrackKind::Audio);
        assert_eq!(summary.tracks[0].channels, Some(8));
        assert_eq!(summary.tracks[1].language, None, "und is no language");
        assert!(summary.tracks[1].hearing_impaired);
    }

    #[test]
    fn audio_alone_has_no_video_summary() {
        let info = MediaInfo {
            streams: vec![MediaStream {
                index: 0,
                kind: StreamKind::Audio,
                codec: "flac".into(),
                ..MediaStream::default()
            }],
            ..MediaInfo::default()
        };
        let summary = summary(&info);
        assert_eq!((summary.video_codec, summary.dynamic_range), (None, None));
    }

    #[test]
    fn hearing_impaired_tracks_by_their_titles() {
        let titled = |title: &str| MediaStream {
            kind: StreamKind::Subtitle,
            title: Some(title.into()),
            ..MediaStream::default()
        };
        assert!(titled("English SDH").is_hearing_impaired());
        assert!(titled("Hearing Impaired").is_hearing_impaired());
        assert!(titled("English (Hearing-Impaired)").is_hearing_impaired());
        assert!(titled("Hard of Hearing").is_hearing_impaired());
        assert!(!titled("Hearing the Score").is_hearing_impaired());
        assert!(!titled("Swedish").is_hearing_impaired());
        assert!(!titled("sdhx").is_hearing_impaired());
        let marked = MediaStream { kind: StreamKind::Subtitle, hearing_impaired: true, ..MediaStream::default() };
        assert!(marked.is_hearing_impaired(), "as the file marks it");
    }
}
