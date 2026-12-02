//! Probing files (scanning.md#reading-a-file): the transcoder reads each
//! scanned file's streams, and the catalog keeps what it found
//! (catalog.md#files): the probe whole, the summary listings use, the
//! file's tracks and its copies' durations.
//!
//! The job finds its files by asking the catalog for those with no probe,
//! or an older prober's, rather than being handed them by the scan: it's
//! queued when a library is added or scanned, and every minute, so files a
//! scan adds are probed within a minute or so of it adding them. Probe jobs
//! run one at a time, and probe one file at a time, so a hard disk is read
//! for one at once (scanning.md#reading-a-file). A file that can't be
//! probed now (gone, a share asleep) is tried again later, waiting longer
//! each time, so it never holds up the rest.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use catalog::{Catalog, CatalogError, MediaSummary, PROBE_AT_MOST, ProbeFailure, Probed, ToProbe, Track, TrackKind};
use integrations::Connections;
use jobs::{BoxFuture, Claim, Class, Done, Handler, JobCx, JobError, Jobs, Schedule};
use sources_api::{Locator, Reader, SourceError, SourcePath};
use transcoder_api::{MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::transcoder::{Transcoder, TranscoderError, Transcoders};

/// The job that probes files; its subject is a location's id, or
/// [`EVERY_LOCATION`].
pub const PROBE: &str = "playback.probe";
/// The subject of a probe job that goes through every location with files
/// to probe.
pub const EVERY_LOCATION: &str = "all";
/// How often every location is looked through for files to probe: files a
/// scan adds after its location's probe job finished wait no longer than
/// this. Looking costs one indexed query a location.
pub const PROBE_EVERY: Duration = Duration::from_secs(60);
/// Files read from the catalog at a time.
const PAGE: u32 = 64;
/// Transcoder errors in a row (not about a file) that end a pass: the
/// transcoder is in trouble, not the files.
const TROUBLE_IN_A_ROW: u32 = 3;

/// Probes files, and runs [`PROBE`] jobs.
pub struct Prober {
    catalog: Catalog,
    connections: Connections,
    transcoders: Transcoders,
    /// The catalog's change counter when copies' durations were last
    /// brought up to date.
    recounted: Mutex<Option<i64>>,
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
    /// The files probed, and those that failed with why (as its code), in
    /// order: [`jobs::ITEMS_KEPT`] of each at most.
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
        Arc::new(Self { catalog, connections, transcoders, recounted: Mutex::default() })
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
            self.probe_location(&transcoder, location, version, &stop, &mut pass).await?;
            if pass.run.stopped {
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

    /// One pass over a location's files. Files a scan adds meanwhile are
    /// in it too: their ids, made from the time, come after the ones
    /// before.
    async fn probe_location(
        &self,
        transcoder: &Transcoder,
        location: Uuid,
        version: u32,
        stop: &impl Fn() -> bool,
        pass: &mut Pass,
    ) -> Result<(), ProbeError> {
        // Files left for later are passed over, by id, so each is tried
        // once a pass.
        let mut after = None;
        loop {
            let files = self.catalog.files_to_probe(location, version, after, PAGE).await?;
            let Some(last) = files.last() else { return Ok(()) };
            after = Some(last.id);
            for file in &files {
                if stop() {
                    pass.run.stopped = true;
                    return Ok(());
                }
                self.probe_file(transcoder, file, version, pass).await?;
            }
        }
    }

    async fn probe_file(
        &self,
        transcoder: &Transcoder,
        file: &ToProbe,
        version: u32,
        pass: &mut Pass,
    ) -> Result<(), ProbeError> {
        let input = match self.input(file).await {
            Input::At(input) => input,
            Input::NotNow => return self.later(file, "it can't be located for the transcoder now", pass).await,
            // Nothing to wait for: it's probed once the proxy comes.
            Input::ProxyOnly => {
                pass.run.skipped += 1;
                return Ok(());
            }
        };
        match transcoder.probe(&input).await {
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
                    if pass.run.probed_files.len() < jobs::ITEMS_KEPT {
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
            if pass.run.failed_files.len() < jobs::ITEMS_KEPT {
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
        let Some(open) = self.connections.get(file.connection) else { return Input::NotNow };
        let Some(backend) = sources_api::source_of(open.as_ref()) else { return Input::NotNow };
        let (Ok(source), Ok(path)) = (backend.at(&file.root), SourcePath::new(&file.path)) else {
            return Input::NotNow;
        };
        let locator = match source.locate(&path, Reader::Transcoder).await {
            Ok(locator) => locator,
            Err(SourceError::NotFound | SourceError::Offline(_)) => return Input::NotNow,
            Err(err) => {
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
        hearing_impaired: stream.title.as_deref().is_some_and(names_hearing_impaired),
    })
}

/// Whether a track's title says it's for the hearing impaired, as
/// FFprobe has no flag for it in most containers.
pub(crate) fn names_hearing_impaired(title: &str) -> bool {
    let title = title.to_lowercase();
    title.split(|c: char| !c.is_alphanumeric()).any(|word| word == "sdh") || title.contains("hearing impaired")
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
    fn retry_item<'a>(&'a self, jobs: &'a Jobs, item: Uuid) -> BoxFuture<'a, Result<bool, String>> {
        Box::pin(async move {
            let Some(location) = self.catalog.forget_probe_failure(item).await.map_err(|err| err.to_string())? else {
                return Ok(false);
            };
            jobs.queue(PROBE, &location.to_string(), Class::Waiting, true).await.map_err(|err| err.to_string())?;
            Ok(true)
        })
    }

    /// Probe jobs run one at a time: a location's and the schedule's would
    /// otherwise read the same files at once.
    fn claims(&self, _subject: &str) -> Vec<Claim> {
        vec![Claim::new(PROBE, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let location = match job.subject.as_str() {
                EVERY_LOCATION => None,
                subject => match subject.parse::<Uuid>() {
                    Ok(location) => Some(location),
                    Err(_) => return Err(JobError::give_up("the subject isn't a location's id")),
                },
            };
            let probed = self.probe(location, || job.should_stop()).await;
            if location.is_none() {
                match self.recount_durations().await {
                    Ok(0) => {}
                    Ok(changed) => tracing::info!(changed, "copies' durations were brought up to date"),
                    Err(err) => tracing::warn!("copies' durations can't be brought up to date: {err}"),
                }
            }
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
            if run.probed > 0
                && let Err(err) =
                    job.queue(crate::previews::PREVIEWS, crate::previews::EVERY_LOCATION, Class::Upkeep).await
            {
                tracing::warn!("seek previews can't be queued for files just probed: {err}");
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
        assert!(names_hearing_impaired("English SDH"));
        assert!(names_hearing_impaired("Hearing Impaired"));
        assert!(!names_hearing_impaired("Swedish"));
        assert!(!names_hearing_impaired("sdhx"));
    }
}
