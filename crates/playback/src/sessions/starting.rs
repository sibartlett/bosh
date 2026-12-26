//! Starting a session on a copy (playback.md#asking-to-play): from where
//! it was asked to, else where the title was left, with its files opened
//! to play as they are, or its transcoder jobs made.

use std::sync::Arc;

use catalog::{Catalog, CopyToPlay, WorkToPlay};
use sources_api::{Locator, Reader, Source, SourceError, SourcePath};
use tokio::sync::watch;
use transcoder_api::{JobRequest, MediaInfo, MediaStream};
use uuid::Uuid;

use super::candidates::Candidate;
use super::ending::end_job;
use super::{
    FilePart, Made, PartText, PlayError, PlayRequest, PlayState, Playback, Remake, Session, SessionPart, Shown, Stream,
    Unplayable, Who,
};
use crate::decide::{Decision, Delivery};
use crate::history::Record;
use crate::output::StreamOut;
use crate::parts;
use crate::quality::Quality;
use crate::queue::{EntryKind, QueueKind, Turn};
use crate::sidecars;
use crate::subtitles;
use crate::transcoder::{Transcoder, TranscoderError};

/// HLS segments' length the transcoder is asked for (playback.md#streams):
/// the first picture waits for a whole segment, converted or read from a
/// waking disk, and players buffer one or two before they play. Copied
/// video is cut at the file's keyframes, so its segments are at least this
/// long.
const SEGMENT_SECONDS: f64 = 4.0;

/// Why trying a copy didn't start it.
pub(super) enum NotStarted {
    /// This copy can't start: the next is tried.
    NextCopy(Unplayable),
    /// No stream can start now: the next copy is tried, as one played as
    /// it is may, and this is the answer if none does.
    NoStream(PlayError),
    /// None will.
    Fail(PlayError),
}

impl Playback {
    /// Where the session starts: where asked, else the resume point in
    /// this copy's edition; never past the end.
    pub(super) async fn start_at(
        &self,
        who: Who,
        work: &WorkToPlay,
        copy: &CopyToPlay,
        duration: Option<i64>,
        asked: Option<i64>,
    ) -> Result<i64, PlayError> {
        let start = match asked {
            Some(start) => start,
            None => self
                .inner
                .catalog
                .progress(who.profile, work.id, &copy.edition_key)
                .await?
                .map_or(0, |p| p.position_in(copy.id, duration)),
        };
        let start = start.max(0);
        Ok(match duration {
            Some(duration) if start >= duration => 0,
            _ => start,
        })
    }

    /// Whether `request`, for a queue's entry and naming no start, begins
    /// `work` from its start though it has a place, as its show's Play does
    /// ([`catalog::Catalog::begins_in_turn`]). One the queue played already
    /// and is asked for again (a reload) goes on, unless it was in its first
    /// minute, with no place of its own yet.
    pub(super) async fn begins_in_turn(
        &self,
        who: Who,
        work: &WorkToPlay,
        request: &PlayRequest,
    ) -> Result<bool, PlayError> {
        let Some(entry) = request.queued.entry else { return Ok(false) };
        if request.start_ms.is_some() || work.kind != "episode" {
            return Ok(false);
        }
        let turn = self.state().queues.turn_of(who.profile, entry, work.id, request.replaces);
        let Some((turn, last)) = turn else { return Ok(false) };
        // What the queue played last is written first, or waited for as it
        // ends: finished only now, it's what makes the place an old one.
        self.write(last).await;
        match turn {
            Turn::ToCome => Ok(self.inner.catalog.begins_in_turn(&request.limits.access, who.profile, work.id).await?),
            Turn::Played => Ok(self
                .state()
                .sessions
                .get(&last)
                .is_some_and(|s| s.work == work.id && s.position < catalog::RESUME_AFTER_MS)),
        }
    }

    /// Starts a copy: opens its files for a direct play, or makes its
    /// transcoder jobs, one per part.
    pub(super) async fn start(
        &self,
        who: Who,
        work: &WorkToPlay,
        candidate: &Candidate<'_>,
        start_ms: Option<i64>,
    ) -> Result<(Session, bool, Option<StreamOut>), NotStarted> {
        let copy = candidate.copy;
        if copy.parts.is_empty() {
            return Err(NotStarted::NextCopy(Unplayable::NoFile));
        }
        let decision = &candidate.decision;
        // Each part's own decision and probe: the first part's are the copy's.
        let plans: Vec<(Option<&MediaInfo>, &Decision)> = std::iter::once((candidate.media.as_ref(), decision))
            .chain(candidate.others.iter().map(|p| (p.media.as_ref(), &p.decision)))
            .collect();
        let mut opened = Vec::with_capacity(copy.parts.len());
        for part in &copy.parts {
            let Some(open) = self.inner.connections.get(part.connection) else {
                return Err(NotStarted::NextCopy(Unplayable::ConnectionClosed));
            };
            let Some(backend) = sources_api::source_of(open.as_ref()) else {
                return Err(NotStarted::NextCopy(Unplayable::NotASource));
            };
            let (Ok(source), Ok(path)) = (backend.at(&part.root), SourcePath::new(&part.path)) else {
                return Err(NotStarted::NextCopy(Unplayable::LocationUnopenable));
            };
            opened.push((source, path));
        }
        // Each part's length as probed; the copy's is theirs together.
        let probed: Option<Vec<i64>> =
            plans.iter().map(|(media, _)| media.and_then(|m| m.duration_ms).filter(|d| *d > 0)).collect();
        let duration = copy.duration.or_else(|| probed.as_ref().map(|lengths| lengths.iter().sum())).filter(|d| *d > 0);
        let start = self.start_at(who, work, copy, duration, start_ms).await.map_err(NotStarted::Fail)?;
        let beside = decision.subtitles.is_some_and(|s| s.delivery == Delivery::Beside);
        // The copy's text tracks, any of which is sent beside the stream
        // when asked.
        let first = plans.first().and_then(|(media, _)| *media);
        // Without a transcoder to read them out, none: a session started
        // while it restarts offers no other tracks, even once it's back.
        let texts: Vec<&MediaStream> = first
            .filter(|_| self.inner.transcoders.current().is_some())
            .map(|m| subtitles::tracks(m).filter(|t| subtitles::is_text(t)).collect())
            .unwrap_or_default();
        // Where the transcoder reads each file: for its stream, or the
        // subtitles beside one; and the subtitle file beside it that shows,
        // to read it out or draw it in.
        let mut parts = Vec::with_capacity(copy.parts.len());
        let mut sidecars = Vec::with_capacity(copy.parts.len());
        for (index, ((part, (source, path)), (media, plan))) in copy.parts.iter().zip(&opened).zip(&plans).enumerate() {
            // Each text track's own in this part: the first part's are
            // its own, another's those like them.
            let owns: Vec<(i64, i64)> = texts
                .iter()
                .filter_map(|track| {
                    let own = if index == 0 {
                        track.index
                    } else {
                        let (first, media) = (first?, (*media)?);
                        let wanted = parts::subtitles_of_part(first, Some(track.index), media);
                        let own = subtitles::chosen(media, &wanted, None)?.track;
                        if !subtitles::is_text(own) {
                            return None;
                        }
                        own.index
                    };
                    Some((track.index, own))
                })
                .collect();
            let input = if decision.stream.is_some() || beside {
                match source.locate(path, Reader::Transcoder).await {
                    Ok(locator) => for_transcoder(locator),
                    Err(SourceError::NotFound | SourceError::Offline(_)) => {
                        return Err(NotStarted::NextCopy(Unplayable::FileMissing));
                    }
                    Err(err) => {
                        tracing::warn!(copy = %copy.id, "a copy can't be located for the transcoder: {err}");
                        None
                    }
                }
            } else if owns.iter().any(|(_, own)| *own < sidecars::FIRST_INDEX) {
                // Only for tracks that may never be asked for: the play
                // goes on without them.
                source.locate(path, Reader::Transcoder).await.ok().and_then(for_transcoder)
            } else {
                None
            };
            let track = plan.subtitles.map(|s| s.track);
            let sidecar = track.and_then(|t| sidecars::path_of(&part.subtitles, t));
            let subtitle_file = match sidecar {
                Some(sidecar) => subtitle_file_for_transcoder(source.as_ref(), sidecar, copy.id).await,
                None => None,
            };
            // A stream made for a subtitle file beside it that can't be
            // read: the copy plays without it as it is, tried after.
            if beside && sidecar.is_some() && subtitle_file.is_none() && candidate.unburned_follows {
                return Err(NotStarted::NextCopy(Unplayable::SubtitlesUnreadable));
            }
            // The subtitle files beside it located at once, not one by one.
            let files = futures_util::future::join_all(owns.iter().map(|(_, own)| {
                let (own, shown_file) = (*own, subtitle_file.clone());
                let source = source.as_ref();
                async move {
                    match sidecars::path_of(&part.subtitles, own) {
                        Some(_) if Some(own) == track => shown_file,
                        Some(sidecar) => subtitle_file_for_transcoder(source, sidecar, copy.id).await,
                        None => None,
                    }
                }
            }))
            .await;
            let part_texts: Vec<PartText> = owns
                .into_iter()
                .zip(files)
                .filter(|((_, own), file)| if *own >= sidecars::FIRST_INDEX { file.is_some() } else { input.is_some() })
                .map(|((copy_track, own), file)| PartText { track: copy_track, own, file })
                .collect();
            sidecars.push(sidecar.is_some());
            parts.push(SessionPart {
                file: Some(part.file),
                start: 0,
                length: None,
                input,
                subtitle_file,
                subtitle_track: track,
                texts: part_texts,
                output: None,
                source: media.map(|m| crate::live::Source::of(m, plan.audio)),
            });
        }
        let several = copy.parts.len() > 1;
        let (stream, lengths, adaptive, output) = match &decision.stream {
            None => {
                // Played as it is, every part's length is known: the
                // candidate is one only then.
                let mut files = Vec::with_capacity(opened.len());
                for (index, (source, path)) in opened.into_iter().enumerate() {
                    let size = match source.stat(&path).await {
                        Ok(Some(entry)) => entry.size,
                        Ok(None) | Err(SourceError::NotFound | SourceError::Offline(_)) => {
                            return Err(NotStarted::NextCopy(Unplayable::FileMissing));
                        }
                        Err(err) => {
                            tracing::warn!(copy = %copy.id, "a copy's file can't be read: {err}");
                            return Err(NotStarted::NextCopy(Unplayable::FileUnreadable));
                        }
                    };
                    let (extension, content_type) = file_type(copy.parts[index].container.as_deref());
                    let name =
                        if several { format!("part{}.{extension}", index + 1) } else { format!("file.{extension}") };
                    files.push(FilePart { source, path, size, content_type, name });
                }
                let lengths = match (&probed, several) {
                    (Some(lengths), true) => lengths.iter().map(|l| Some(*l)).collect(),
                    _ => vec![duration],
                };
                (Stream::Files(files), lengths, false, None)
            }
            Some(_) => {
                let Some(transcoder) = self.inner.transcoders.current() else {
                    return Err(NotStarted::NoStream(PlayError::Unavailable(Unplayable::TranscoderDown)));
                };
                // The part it starts in, where every part's length is
                // known: that part's job starts there, the others when the
                // player gets to them. Otherwise every part's waits.
                let starting = match &probed {
                    _ if !several => Some((0, start)),
                    Some(lengths) => Some(parts::at(&parts::starts(lengths), start)),
                    None => None,
                };
                // The part it starts in first: its stream comes before the
                // others, which wait, take anything of the transcoder's.
                let first = starting.map_or(0, |(at, _)| at);
                let order = std::iter::once(first).chain((0..parts.len()).filter(|i| *i != first));
                let mut made_parts: Vec<Option<(transcoder_api::JobCreated, JobRequest)>> = vec![None; parts.len()];
                for index in order {
                    let (media, plan) = plans[index];
                    let made = match &plan.stream {
                        Some(stream) => {
                            let from = starting.filter(|(at, _)| *at == index).map(|(_, offset)| offset);
                            let part = &parts[index];
                            self.create_job(&transcoder, work, candidate, part, sidecars[index], media, stream, from)
                                .await
                        }
                        None => Err(NotStarted::NextCopy(Unplayable::PartPlaysAsItIs)),
                    };
                    match made {
                        Ok(made) => made_parts[index] = Some(made),
                        Err(err) => {
                            for (created, _) in made_parts.iter().flatten() {
                                end_job(&transcoder, &created.id).await;
                            }
                            return Err(err);
                        }
                    }
                }
                let mut jobs: Vec<String> = Vec::with_capacity(parts.len());
                let mut remade: Vec<Option<(JobRequest, Made)>> = Vec::with_capacity(parts.len());
                let mut lengths = Vec::with_capacity(parts.len());
                let mut variants = u32::MAX;
                // Every part made, or it returned.
                if made_parts.iter().any(Option::is_none) {
                    for (created, _) in made_parts.iter().flatten() {
                        end_job(&transcoder, &created.id).await;
                    }
                    return Err(NotStarted::NoStream(PlayError::Unavailable(Unplayable::PartStreamFailed)));
                }
                let made_parts: Vec<_> = made_parts.into_iter().flatten().collect();
                // The part it starts in: what plays first.
                let mut output = None;
                for (index, (created, request)) in made_parts.into_iter().enumerate() {
                    let (media, _) = plans[index];
                    let out = StreamOut::of(&request, &created);
                    if index == first {
                        output = Some(out.clone());
                    }
                    parts[index].output = several.then_some(out);
                    remade.push(Remake::of(request, &created));
                    let probed_length = media.and_then(|m| m.duration_ms).filter(|d| *d > 0);
                    lengths.push(Some(created.duration_ms).filter(|d| *d > 0).or(probed_length));
                    variants = variants.min(created.variants);
                    jobs.push(created.id);
                }
                if !several {
                    lengths = vec![lengths[0].or(duration)];
                    // Not made again: one job is lost only with the
                    // transcoder (a restart), and the player plays again.
                    remade.clear();
                }
                let remake = Arc::new(Remake { parts: remade, ..Remake::default() });
                (Stream::Hls { transcoder, jobs, variants, remake }, lengths, variants > 0, output)
            }
        };
        let starts = parts::starts(&lengths.iter().map(|l| l.unwrap_or(0)).collect::<Vec<_>>());
        for ((part, at), length) in parts.iter_mut().zip(&starts).zip(&lengths) {
            part.start = *at;
            part.length = *length;
        }
        let duration =
            if several { lengths.iter().copied().sum::<Option<i64>>() } else { lengths[0] }.filter(|d| *d > 0);
        // The transcoder says where the picture and sound end, which may be
        // before the file does, and the place asked for past that: from the
        // start, as past the file's end.
        let start = if duration.is_some_and(|duration| start >= duration) { 0 } else { start };
        // Where a part starts is known only while every part before it has
        // a length.
        let known = parts::known(lengths.iter().copied()).min(starts.len());
        let timeline = match self.inner.catalog.timeline_of(copy.id, Some(&starts[..known])).await {
            Ok(timeline) => timeline,
            Err(err) => {
                tracing::warn!(copy = %copy.id, "a copy's markers can't be read: {err}");
                catalog::Timeline::default()
            }
        };
        let credits = timeline.credits_from(duration);
        let first = &parts[0];
        let now = self.now();
        let session = Session {
            id: self.inner.context.new_id(),
            key: self.new_key(),
            profile: who.profile,
            device: who.device,
            work: work.id,
            copy: copy.id,
            edition_key: copy.edition_key.clone(),
            title: work.title.clone(),
            entry_kind: if work.kind == "episode" {
                EntryKind::Episode
            } else if work.kind == "track" {
                EntryKind::Track
            } else {
                EntryKind::Film
            },
            queue_kind: QueueKind::of(&work.kind).unwrap_or(QueueKind::Video),
            extra: work.kind == "extra",
            duration,
            timeline,
            credits,
            method: decision.method,
            stream,
            position: start,
            state: PlayState::Buffering,
            dirty: false,
            viewing: catalog::Viewing::default(),
            last_report: now,
            ended: None,
            chosen: Quality::Original,
            auto: None,
            change: None,
            network: None,
            kept: None,
            played: false,
            // Beside the stream only where the transcoder can read them.
            subtitles: decision.subtitles.filter(|s| match s.delivery {
                Delivery::Beside if sidecars[0] => first.subtitle_file.is_some(),
                Delivery::Beside => first.input.is_some(),
                Delivery::Burned if sidecars[0] => first.subtitle_file.is_some(),
                _ => true,
            }),
            subtitles_asked: candidate.asked,
            subtitles_for: candidate.liked.clone(),
            parts,
            cut: watch::channel(false).0,
            record: Record::new(self.inner.context.new_id(), self.wall_ms()),
            shown: Shown::default(),
            stopped: None,
            gave_way: false,
        };
        Ok((session, adaptive, output))
    }

    /// Makes a part's transcoder job: started at `from` (ms in the part),
    /// or, with none, when the player first asks for one of its segments.
    #[allow(clippy::too_many_arguments)]
    async fn create_job(
        &self,
        transcoder: &Transcoder,
        work: &WorkToPlay,
        candidate: &Candidate<'_>,
        part: &SessionPart,
        sidecar: bool,
        media: Option<&MediaInfo>,
        plan: &crate::decide::StreamPlan,
        from: Option<i64>,
    ) -> Result<(transcoder_api::JobCreated, JobRequest), NotStarted> {
        let copy = candidate.copy;
        let Some(input) = part.input.clone() else {
            return Err(NotStarted::NextCopy(Unplayable::TranscoderCantRead));
        };
        // A subtitle file drawn in is read from its own path. One that
        // can't be is left out: the copy plays without it as it is, where
        // that's tried after, else converted anyway.
        let subtitle = match (&plan.subtitle, sidecar) {
            (Some(_), true) => match &part.subtitle_file {
                Some(file) => {
                    Some(transcoder_api::SubtitleBurnRequest { stream_index: None, external_path: Some(file.clone()) })
                }
                None if candidate.unburned_follows => {
                    return Err(NotStarted::NextCopy(Unplayable::SubtitlesUnreadable));
                }
                None => None,
            },
            (subtitle, _) => subtitle.clone(),
        };
        let request = JobRequest {
            input,
            media: media.map(sidecars::without),
            label: Some(match work.year {
                Some(year) => format!("{} ({year})", work.title),
                None => work.title.clone(),
            }),
            video: plan.video.clone(),
            audio: plan.audio.clone(),
            segment_seconds: Some(SEGMENT_SECONDS),
            start_ms: from,
            deferred: from.is_none(),
            segment_format: plan.segments,
            variants: plan.variants.clone(),
            subtitle,
            ..JobRequest::default()
        };
        match transcoder.create_job(&request).await {
            // Made again, it starts when asked.
            Ok(created) => {
                if !created.learned.is_empty()
                    && let Some(file) = part.file
                    && let Some(was) = copy.parts.iter().find(|p| p.file == file).and_then(|p| p.probe.clone())
                {
                    tokio::spawn(keep_learned(self.inner.catalog.clone(), file, was, created.learned.clone()));
                }
                Ok((created, JobRequest { start_ms: None, deferred: true, ..request }))
            }
            // The transcoder can't read this file: another copy may.
            Err(err @ TranscoderError::Refused { status: 400 | 404 | 500, .. }) => {
                tracing::warn!(copy = %copy.id, "the transcoder can't make a copy's stream: {err}");
                Err(NotStarted::NextCopy(Unplayable::StreamFailed))
            }
            Err(err) => {
                tracing::warn!("the transcoder can't make a stream: {err}");
                Err(NotStarted::NoStream(PlayError::Unavailable(Unplayable::TranscoderBusy)))
            }
        }
    }
}

/// Keeps with `file`'s probe what a job read of its video that the probe
/// didn't say ([`transcoder_api::JobCreated::learned`]: Rockchip's
/// details), so no job reads it again, after a restart included. `was` is
/// the probe the job was given: a scan's newer one, of a file replaced
/// meanwhile, stands.
pub(crate) async fn keep_learned(
    catalog: Catalog,
    file: Uuid,
    was: String,
    learned: Vec<transcoder_api::LearnedVideo>,
) {
    let kept = async {
        let Ok(mut media) = serde_json::from_str::<MediaInfo>(&was) else { return Ok(false) };
        if !media.learn(&learned) {
            return Ok(false);
        }
        let Ok(now) = serde_json::to_string(&media) else { return Ok(false) };
        catalog.probe_learned(file, &was, &now).await
    };
    if let Err(err) = kept.await {
        tracing::warn!(%file, "what a job read of a file can't be kept: {err}");
    }
}

/// A direct play's file name and type, by its container.
fn file_type(container: Option<&str>) -> (&'static str, &'static str) {
    match container {
        Some("mp4") => ("mp4", "video/mp4"),
        Some("m4v") => ("m4v", "video/mp4"),
        Some("mov") => ("mov", "video/quicktime"),
        Some("mkv") => ("mkv", "video/x-matroska"),
        Some("webm") => ("webm", "video/webm"),
        Some("ts") => ("ts", "video/mp2t"),
        Some("avi") => ("avi", "video/x-msvideo"),
        Some("mp3") => ("mp3", "audio/mpeg"),
        Some("flac") => ("flac", "audio/flac"),
        Some("ogg") => ("ogg", "audio/ogg"),
        _ => ("bin", "application/octet-stream"),
    }
}

/// A subtitle file beside a copy's file as the transcoder reads it: from
/// disk only.
async fn subtitle_file_for_transcoder(source: &dyn Source, sidecar: &str, copy: Uuid) -> Option<String> {
    let sidecar = SourcePath::new(sidecar).ok()?;
    match source.locate(&sidecar, Reader::Transcoder).await {
        Ok(Locator::Path(path)) => path.into_os_string().into_string().ok(),
        Ok(_) => None,
        // One gone since the scan (the next finds it gone), or its source
        // offline, which the play's own file says louder.
        Err(err @ (SourceError::NotFound | SourceError::Offline(_))) => {
            tracing::debug!(%copy, "a subtitle file can't be located for the transcoder: {err}");
            None
        }
        Err(err) => {
            tracing::warn!(%copy, "a subtitle file can't be located for the transcoder: {err}");
            None
        }
    }
}

/// Where the transcoder reads a file it's been located at: a path, or an
/// address of plain HTTP; `None` for the read proxy, which isn't built, as
/// no backend needs it yet.
pub(crate) fn for_transcoder(locator: Locator) -> Option<String> {
    match locator {
        Locator::Path(path) => path.into_os_string().into_string().ok(),
        Locator::Url { url, .. } if url.scheme() == "http" => Some(url.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_direct_plays_name_comes_from_its_container() {
        assert_eq!(file_type(Some("mkv")), ("mkv", "video/x-matroska"));
        assert_eq!(file_type(Some("../../etc")), ("bin", "application/octet-stream"));
        assert_eq!(file_type(None).0, "bin");
    }
}
