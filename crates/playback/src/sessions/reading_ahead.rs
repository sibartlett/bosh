//! Reading ahead (playback.md#reading-ahead): what a play would read
//! first, read by the transcoder before it's asked for.

use std::time::Duration;

use sources_api::Locator;
use transcoder_api::VideoMode;

use super::asking::Subtitled;
use super::candidates::candidates;
use super::{PlayError, PlayRequest, Playback, Who};
use crate::decide::Method;
use crate::parts;

/// A file read ahead for a profile ([`Playback::read_ahead`]) isn't read
/// ahead again for it, from the same place, this soon: it's in the cache.
const READ_AHEAD_AGAIN: Duration = Duration::from_secs(60);
/// Reads ahead remembered at most, for every profile.
const READS_AHEAD_KEPT: usize = 4096;
/// Reads ahead under way at once, for every profile.
const READING_AHEAD_AT_MOST: usize = 4;

impl Playback {
    /// Has the transcoder read ahead what playing `request` would read
    /// first (playback.md#reading-ahead): the file of the copy the server
    /// would choose, from where it would start (the resume point, unless
    /// asked), so that it comes from a cache, and the disk is awake, when
    /// it plays. Asked as a work's page opens and as its Play is pointed
    /// at. It starts no session, so the device's own plays on. The same
    /// file from the same place isn't read again for the profile within
    /// [`READ_AHEAD_AGAIN`]. Whether a read was asked for; it goes on in
    /// the background.
    pub async fn read_ahead(&self, who: Who, mut request: PlayRequest) -> Result<bool, PlayError> {
        let Some(transcoder) = self.inner.transcoders.current() else { return Ok(false) };
        // Counted with the profile's plays: each reads the catalog.
        self.count_play(who.profile)?;
        let profile = request.profile.clone().bounded();
        let work =
            self.inner.catalog.work_to_play(&request.limits.access, request.work).await?.ok_or(PlayError::NotFound)?;
        // As `play_counted` chooses: a copy named that can't be reached
        // leaves the choice to the server, and limits that allow no
        // conversion keep to the copies played as they are.
        if request.copy.is_some_and(|copy| !work.copies.iter().any(|c| c.id == copy && c.reachable())) {
            request.copy = None;
        }
        let asking = self.asking(who, &request).await;
        // The profile's audio and subtitle settings, read at once.
        let settings = self.inner.catalog.tracks_wanted(who.profile).await;
        let wanted = self.subtitles_wanted(who, &request, settings.subtitles).await;
        let wanted = Subtitled { replaced: self.replaced_subtitles(who, &request, &wanted), wanted };
        let can_convert = request.limits.conversion && self.settings().convert_video;
        // Read even with a track asked for: a copy without it goes by them.
        let audio_languages = settings.audio.languages(work.original_language.as_deref());
        let candidates =
            candidates(&work, &request, &profile, self.converter(), can_convert, &asking, &wanted, &audio_languages)?;
        // The copy that would play: the first, as `play_counted` tries them.
        let Some(candidate) =
            candidates.iter().find(|c| request.limits.conversion || c.decision.method == Method::Direct)
        else {
            return Ok(false);
        };
        let copy = candidate.copy;
        let lengths: Option<Vec<i64>> = std::iter::once(candidate.media.as_ref())
            .chain(candidate.others.iter().map(|p| p.media.as_ref()))
            .map(|media| media.and_then(|m| m.duration_ms).filter(|d| *d > 0))
            .collect();
        let duration = copy.duration.or_else(|| lengths.as_ref().map(|l| l.iter().sum())).filter(|d| *d > 0);
        let start = self.start_at(who, &work, copy, duration, request.start_ms).await?;
        // The part it starts in, and where in it.
        let (index, offset) = match &lengths {
            _ if copy.parts.len() == 1 => (0, start),
            Some(lengths) => parts::at(&parts::starts(lengths), start),
            None => (0, 0),
        };
        let Some(part) = copy.parts.get(index) else { return Ok(false) };
        // A file on the transcoder's disks only: an address is read as it
        // plays.
        let located = crate::transcoder::locate(&self.inner.connections, part.connection, &part.root, &part.path).await;
        let Ok(Locator::Path(path)) = located else { return Ok(false) };
        let Ok(path) = path.into_os_string().into_string() else { return Ok(false) };
        // Within ten seconds is the same place: a read covers more.
        let what = format!("{}@{}", path, offset / 10_000);
        let key = (who.profile, what);
        {
            let now = self.now();
            let mut state = self.state();
            if state.read_ahead.get(&key).is_some_and(|at| now.saturating_sub(*at) < READ_AHEAD_AGAIN) {
                return Ok(false);
            }
            // A few at a time: each holds a request to the transcoder, which
            // reads one file at a time on each drive, two in all. Refused as
            // too many, it may be asked again at once.
            if state.reading_ahead >= READING_AHEAD_AT_MOST {
                return Err(PlayError::TooMany);
            }
            if state.read_ahead.len() >= READS_AHEAD_KEPT {
                state.read_ahead.retain(|_, at| now.saturating_sub(*at) < READ_AHEAD_AGAIN);
                if state.read_ahead.len() >= READS_AHEAD_KEPT {
                    return Err(PlayError::TooMany);
                }
            }
            state.read_ahead.insert(key.clone(), now);
            state.reading_ahead += 1;
        }
        // Its video copied: cut at the file's keyframes, which a file without
        // an index of its own has read in the background meanwhile.
        let copied = candidate
            .decision
            .stream
            .as_ref()
            .and_then(|s| s.video.as_ref())
            .is_some_and(|v| v.mode == VideoMode::Copy);
        let this = self.clone();
        tokio::spawn(async move {
            let put_off = match transcoder.prefetch(&path, offset).await {
                Ok(read) => {
                    tracing::debug!(
                        "read ahead at {offset} ms: {} bytes in {} ms{}",
                        read.bytes,
                        read.elapsed_ms,
                        read.skipped.as_ref().map(|why| format!(" (skipped: {why})")).unwrap_or_default()
                    );
                    read.skipped.is_some() || read.stopped
                }
                Err(err) => {
                    tracing::debug!("the transcoder can't read ahead now: {err}");
                    true
                }
            };
            if copied && let Err(err) = transcoder.keyframes(&path).await {
                tracing::debug!("the transcoder can't index keyframes: {err}");
            }
            let mut state = this.state();
            state.reading_ahead = state.reading_ahead.saturating_sub(1);
            // Put off or cut short (a playback was starting, the
            // transcoder unreachable): it may be asked again.
            if put_off {
                state.read_ahead.remove(&key);
            }
        });
        Ok(true)
    }
}
