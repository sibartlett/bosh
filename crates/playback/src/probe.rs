//! Probing files (scanning.md#reading-a-file): the transcoder reads each
//! scanned file's streams, and the catalog keeps what it found
//! (catalog.md#files): the probe whole, the summary listings use, the
//! file's tracks and its copies' durations.
//!
//! The job finds its files by asking the catalog for those with no probe,
//! or an older prober's, rather than being handed them by the scan: it's
//! queued when a library is added or scanned, and on a schedule, so files
//! a scan adds are probed soon after whatever queued the scan. Within a
//! location files are probed one at a time, so a hard disk is read for one
//! at once (scanning.md#reading-a-file).

use std::sync::Arc;
use std::time::Duration;

use catalog::{Catalog, CatalogError, MediaSummary, PROBE_AT_MOST, Probed, ToProbe, Track, TrackKind};
use integrations::Connections;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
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

/// Probes files, and runs [`PROBE`] jobs.
pub struct Prober {
    catalog: Catalog,
    connections: Connections,
    transcoders: Transcoders,
}

/// What a pass over a location did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProbeRun {
    /// Files probed and kept.
    pub probed: usize,
    /// Files the transcoder can't read, recorded so.
    pub failed: usize,
    /// Files left for another pass: gone, changed meanwhile, or not
    /// readable now.
    pub skipped: usize,
    /// It stopped early, as asked.
    pub stopped: bool,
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
        Arc::new(Self { catalog, connections, transcoders })
    }

    /// The schedule that looks through every location for files to probe.
    pub fn schedule() -> Schedule {
        Schedule {
            name: PROBE.to_owned(),
            every: PROBE_EVERY,
            kind: PROBE,
            subject: EVERY_LOCATION.to_owned(),
            class: Class::Upkeep,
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
        let mut run = ProbeRun::default();
        for location in locations {
            self.probe_location(&transcoder, location, version, &stop, &mut run).await?;
            if run.stopped {
                break;
            }
        }
        Ok(run)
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
        run: &mut ProbeRun,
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
                    run.stopped = true;
                    return Ok(());
                }
                self.probe_file(transcoder, file, version, run).await?;
            }
        }
    }

    async fn probe_file(
        &self,
        transcoder: &Transcoder,
        file: &ToProbe,
        version: u32,
        run: &mut ProbeRun,
    ) -> Result<(), ProbeError> {
        let Some(input) = self.input(file).await else {
            run.skipped += 1;
            return Ok(());
        };
        match transcoder.probe(&input).await {
            Ok((info, body)) => {
                if body.len() > PROBE_AT_MOST {
                    return self.failed(file, version, "its probe is longer than 64 KiB", run).await;
                }
                let probed =
                    Probed { probe: String::from_utf8_lossy(&body).into_owned(), version, media: summary(&info) };
                if self.catalog.probed(file, &probed).await? {
                    run.probed += 1;
                } else {
                    run.skipped += 1;
                }
                Ok(())
            }
            // FFprobe can't read it: not media, or broken. Trying again
            // finds the same, until it changes.
            Err(err @ TranscoderError::Refused { status: 400 | 500, .. }) if is_rejection(&err) => {
                self.failed(file, version, &rejection(&err), run).await
            }
            // An answer that isn't a probe: the same again next time.
            Err(err @ TranscoderError::Unreadable(_)) => self.failed(file, version, &err.to_string(), run).await,
            // Gone since the scan (it notices), or a share asleep, a probe
            // that timed out: another pass tries again.
            Err(TranscoderError::Refused { status: 404 | 500 | 504, code, message }) => {
                tracing::warn!(file = %file.id, %code, "a file can't be probed now: {message}");
                run.skipped += 1;
                Ok(())
            }
            // The transcoder itself is in trouble (gone, busy, another
            // version): the job tries again later.
            Err(err) => Err(err.into()),
        }
    }

    async fn failed(&self, file: &ToProbe, version: u32, why: &str, run: &mut ProbeRun) -> Result<(), ProbeError> {
        tracing::warn!(file = %file.id, path = %file.path, "a file can't be probed: {why}");
        if self.catalog.probe_failed(file, version, why).await? {
            run.failed += 1;
        } else {
            run.skipped += 1;
        }
        Ok(())
    }

    /// What the transcoder is given to read the file: its path where its
    /// source has one, or an `http://` address. `None` when the file can't
    /// be located now (its connection closed, the file gone), or only
    /// through the read proxy, which comes with the first backend that
    /// needs it (integrations.md#locators-and-the-read-proxy).
    async fn input(&self, file: &ToProbe) -> Option<String> {
        let open = self.connections.get(file.connection)?;
        let backend = sources_api::source_of(open.as_ref())?;
        let source = backend.at(&file.root).ok()?;
        let path = SourcePath::new(&file.path).ok()?;
        let locator = match source.locate(&path, Reader::Transcoder).await {
            Ok(locator) => locator,
            Err(SourceError::NotFound | SourceError::Offline(_)) => return None,
            Err(err) => {
                tracing::warn!(file = %file.id, "a file can't be located for the transcoder: {err}");
                return None;
            }
        };
        match locator {
            Locator::Path(path) => path.into_os_string().into_string().ok(),
            Locator::Url { url, .. } if url.scheme() == "http" => Some(url.to_string()),
            Locator::Url { .. } | Locator::Proxy => {
                tracing::debug!(file = %file.id, "a file can be read by the transcoder only through the read proxy");
                None
            }
        }
    }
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
fn names_hearing_impaired(title: &str) -> bool {
    let title = title.to_lowercase();
    title.split(|c: char| !c.is_alphanumeric()).any(|word| word == "sdh") || title.contains("hearing impaired")
}

impl Handler for Prober {
    fn kind(&self) -> &'static str {
        PROBE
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
            let run = match self.probe(location, || job.should_stop()).await {
                Ok(run) => run,
                // The schedule looks again soon: no failure to retry.
                Err(err @ (ProbeError::NoTranscoder | ProbeError::NoFfprobe)) if location.is_none() => {
                    tracing::debug!("no files are probed: {err}");
                    return Ok(Done::Finished);
                }
                Err(err) => return Err(JobError::retry(err.to_string())),
            };
            if run.probed + run.failed + run.skipped > 0 {
                tracing::info!(
                    subject = %job.subject,
                    probed = run.probed,
                    failed = run.failed,
                    skipped = run.skipped,
                    "files were probed"
                );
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
