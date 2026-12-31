//! A channel as HLS: the live channels the transcoder makes of a tuner's
//! buffer, the channel's own and smaller ones, which of them each session
//! reads, and when each ends.

use std::sync::Arc;
use std::time::Duration;

use live_api::Quality;
use playback::Transcoder;
use uuid::Uuid;

use super::buffer::From;
use super::tuner::{Hls, Tuner};
use super::{Gone, Inner, Tuning, gone_by_id, gone_by_key, same_key};

/// How long a session choosing a tuner's live channel waits for the
/// picture another of its live channels is reading, and how often it asks.
const PICTURE_WAIT: Duration = Duration::from_secs(5);
const PICTURE_EVERY: Duration = Duration::from_millis(100);

/// How long a smaller live channel the transcoder had no slot for isn't
/// made again: its sessions read the channel's own meanwhile.
const NO_SLOT_FOR: Duration = Duration::from_secs(60);

/// The most lines a picture has whose player asked for a smaller one
/// ([`Tuning::smaller`]).
pub const SMALLER: u32 = 1080;

/// Why a tuner's HLS wasn't made.
#[derive(Debug, thiserror::Error)]
pub(super) enum HlsError {
    /// The tuner stopped: the channel went off air, or no one watches.
    #[error("the channel's tuner stopped")]
    Stopped,
    /// The transcoder refused it.
    #[error("{0}")]
    Transcoder(String),
}

impl Tuning {
    /// The transcoder and live channel of the session with `key`, for its
    /// HLS: made now for a raw stream's session falling back to it. The
    /// session is seen once what's asked was read ([`Tuning::seen`]).
    pub async fn hls(&self, key: &str) -> Result<(Transcoder, String), Gone> {
        let (id, tuner, fits, chosen) = {
            let state = self.0.state();
            match state.sessions.values().find(|s| same_key(&s.key, key)) {
                Some(session) => {
                    // What the HLS sends counts for who's watching, as the
                    // raw stream's does.
                    playback::traffic::name(session.viewer.profile, || {
                        Some(playback::traffic::Device::from(&session.client))
                    });
                    (session.id, session.tuner.clone(), session.fits, session.hls)
                }
                None => return Err(gone_by_key(&state, key)),
            }
        };
        let transcoder = self.0.transcoder().ok_or(Gone::NotFound)?;
        // A raw stream's session falling back to HLS: its channel is chosen
        // now, as a session sent HLS has its chosen as it starts.
        let (mut hls, just_chosen) = match chosen {
            Some(hls) => (hls, false),
            None => {
                let reading = self.0.choose_hls(&tuner, fits).await;
                let mut state = self.0.state();
                match state.sessions.get_mut(&id) {
                    Some(session) if session.hls.is_none() => {
                        let hls = reading.keep();
                        session.hls = Some(hls);
                        (hls, true)
                    }
                    // Chosen meanwhile, by another read or its player asking
                    // for a smaller picture; or it ended: this one's given back.
                    other => (other.and_then(|session| session.hls).ok_or(Gone::NotFound)?, false),
                }
            }
        };
        let (mut retried, mut fell_back) = (false, false);
        let (made, fresh) = loop {
            match self.0.read_hls(&tuner, &transcoder, hls).await {
                Ok(Some(made)) => break made,
                // No one reads it now: its session ended, or moved to a
                // smaller one meanwhile (once a session), read instead.
                Ok(None) => match self.0.state().sessions.get(&id).and_then(|session| session.hls) {
                    Some(now) if now != hls && !retried => {
                        hls = now;
                        retried = true;
                    }
                    _ => return Err(Gone::NotFound),
                },
                // The channel's own in place of a smaller one, chosen for its
                // screen or network ([`Inner::falls_back`]). Not for a player
                // that asked for a smaller picture: it can't show the
                // channel's.
                Err(err)
                    if !fell_back
                        && !self.0.state().sessions.get(&id).is_some_and(|s| s.asked_smaller)
                        && self.0.falls_back(&tuner, hls, &err).await =>
                {
                    fell_back = true;
                    {
                        let mut state = self.0.state();
                        match state.sessions.get_mut(&id) {
                            Some(session) if session.hls == Some(hls) => session.hls = Some(None),
                            _ => return Err(Gone::NotFound),
                        }
                    }
                    self.0.let_go(&tuner, hls);
                    hls = None;
                }
                Err(err) => {
                    tracing::warn!(channel = %tuner.channel.id, "the transcoder can't make the channel's HLS: {err}");
                    return Err(Gone::NotFound);
                }
            }
        };
        // A channel holds what came since it was made: its readers are told
        // as it's made again, and a session as it chooses it.
        if fresh {
            self.0.made_again(&tuner, hls, made.since);
        } else if (just_chosen || fell_back)
            && let Some(session) = self.0.state().sessions.get_mut(&id)
        {
            session.held_from = session.held_from.max(Some(made.since));
        }
        if self.0.state().sessions.get(&id).is_none_or(|s| !s.accepts_output(&made.id)) {
            return Err(Gone::NotFound);
        }
        Ok((made.transcoder, made.id))
    }

    /// `profile`'s session `id`'s player can't show the channel's picture
    /// as big as the transcoder makes it (a browser that can't decode 4K
    /// H.264): its HLS has at most [`SMALLER`] lines from now (fewer where
    /// its screen or network fits fewer), from a smaller channel the
    /// sessions reading that size share, while others watching keep
    /// theirs; asked again, `true` still. `false` where there's nothing
    /// smaller to give: the picture it reads isn't known to be taller (a
    /// radio channel has none).
    pub async fn smaller(&self, profile: Uuid, id: Uuid) -> Result<bool, Gone> {
        let (tuner, asked, fits, reads) = {
            let state = self.0.state();
            match state.sessions.get(&id).filter(|s| s.viewer.profile == profile) {
                Some(session) if session.bound.is_some() => return Ok(false),
                Some(session) => {
                    // Moved to the 1080p feed for it, while it's still on one (a failover may have left it).
                    let on_own = session.own_smaller && {
                        let feed = session.tuner.state().feed;
                        session.tuner.feeds.get(feed).is_some_and(|f| f.quality == Some(Quality::Fhd))
                    };
                    (session.tuner.clone(), session.asked_smaller || on_own, session.fits, session.hls.flatten())
                }
                None => return Err(gone_by_id(&state, profile, id)),
            }
        };
        if self.0.transcoder().is_none() {
            return Ok(false);
        }
        // Asked already (its answer lost, asked again): it has it.
        if asked {
            return Ok(true);
        }
        // The lines of the picture it reads: the channel's, or fewer where
        // its channel is smaller.
        let made =
            self.0.picture(&tuner).await.map(|picture| reads.map_or(picture, |lines| picture.min(i64::from(lines))));
        // At most 1080 lines, fewer where its screen or network fits fewer.
        let lines = fits.map_or(SMALLER, |fits| fits.min(SMALLER));
        if !made.is_some_and(|made| made > i64::from(lines)) {
            return Ok(false);
        }
        // The channel's own 1080p feed, where it has one and its provider a
        // connection free: the picture comes from the source, and the
        // transcoder does far less. Only for a tuner no one else uses.
        if lines == SMALLER && self.0.to_own_smaller(&tuner, id).await {
            let mut state = self.0.state();
            let now = self.0.now();
            return match state.sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) {
                Some(session) => {
                    session.held_from = Some(now);
                    Ok(true)
                }
                None => Err(gone_by_id(&state, profile, id)),
            };
        }
        let now = self.0.now();
        let left = {
            let mut state = self.0.state();
            match state.sessions.get_mut(&id).filter(|s| s.viewer.profile == profile) {
                Some(session) if !session.asked_smaller => {
                    let left = session.hls.replace(Some(lines));
                    session.asked_smaller = true;
                    // Its channel holds only what comes from now.
                    session.held_from = Some(now);
                    tuner.ask(lines, true);
                    tracing::info!(channel = %tuner.channel.id, session = %id, "a player asked for the channel at {lines}p");
                    left
                }
                Some(_) => None,
                None => return Err(gone_by_id(&state, profile, id)),
            }
        };
        // The channel it read before: counted after the new one, so one
        // it reads still isn't ended.
        if let Some(left) = left {
            self.0.let_go(&tuner, left);
        }
        // A channel of that size made already holds what came since then.
        let made = tuner.hls.lock().await.get(&Some(lines)).map(|made| made.since);
        if let Some(since) = made
            && let Some(session) = self.0.state().sessions.get_mut(&id)
            && session.hls == Some(Some(lines))
        {
            session.held_from = Some(since);
        }
        Ok(true)
    }
}

/// The lines of a channel's picture, as a live channel's plan reads its
/// input: 0 for radio; none while not known.
fn picture_of(plan: &transcoder_api::LivePlan) -> Option<i64> {
    if plan.video == "none" { Some(0) } else { plan.height }
}

/// A live channel of a tuner's counted as read by a session not holding it
/// yet ([`Inner::choose_hls`]): given back as it's dropped, unless kept.
pub(super) struct Reading<'a> {
    inner: &'a Inner,
    tuner: Arc<Tuner>,
    pub(super) hls: Option<u32>,
    kept: bool,
}

impl Reading<'_> {
    /// Its session holds it now: given back as that ends.
    pub(super) fn keep(mut self) -> Option<u32> {
        self.kept = true;
        self.hls
    }
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.inner.let_go(&self.tuner, self.hls);
        }
    }
}

/// A live channel just made, not kept yet: ended in the background should
/// what made it be dropped first.
struct Orphan(Option<(Transcoder, String)>);

impl Orphan {
    fn id(&self) -> &str {
        self.0.as_ref().map_or("", |(_, id)| id)
    }

    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Orphan {
    fn drop(&mut self) {
        if let (Some((transcoder, id)), Ok(runtime)) = (self.0.take(), tokio::runtime::Handle::try_current()) {
            runtime.spawn(async move {
                end_live(&transcoder, &id).await;
            });
        }
    }
}

/// The lines a session's screen and network fit, a rung down the ladder
/// of sizes live channels are made at (480, 720, 1080, 1440, 2160): so
/// screens of nearly the same size share one; 480 at least (a size the
/// encoders take), and over 2160 as it is.
pub(super) fn rung(lines: u32) -> u32 {
    const RUNGS: [u32; 5] = [480, 720, 1080, 1440, 2160];
    if lines > 2160 { lines } else { RUNGS.iter().rev().copied().find(|rung| *rung <= lines).unwrap_or(480) }
}

/// Ends the live channel `id` on `transcoder`; what fails is logged.
async fn end_live(transcoder: &Transcoder, id: &str) {
    if let Err(err) = transcoder.delete_live(id).await {
        tracing::warn!("the transcoder's live channel can't be ended: {err}");
    }
}

/// Ends every live channel the transcoder makes of the tuner, each on the
/// transcoder that made it.
pub(super) async fn end_hls(tuner: &Tuner) {
    let made: Vec<Hls> = tuner.hls.lock().await.drain().map(|(_, made)| made).collect();
    for made in made {
        end_live(&made.transcoder, &made.id).await;
    }
}

impl Inner {
    /// Which of the tuner's live channels a session reads whose screen and
    /// network fit `fits` lines ([`Inner::hls_key`]), counted as read by
    /// it before it's made, so it isn't ended as no one's: given back with
    /// [`Inner::let_go`] as the [`Reading`] is dropped, unless its session
    /// keeps it.
    pub(super) async fn choose_hls<'a>(&'a self, tuner: &Arc<Tuner>, fits: Option<u32>) -> Reading<'a> {
        let hls = self.hls_key(tuner, fits).await;
        if let Some(lines) = hls {
            tuner.ask(lines, true);
        }
        Reading { inner: self, tuner: tuner.clone(), hls, kept: false }
    }

    /// As [`Inner::read_hls`], of the live channel `reading` chose, or the
    /// channel's own in its place ([`Inner::falls_back`]).
    pub(super) async fn read_chosen<'a>(
        &'a self,
        tuner: &Arc<Tuner>,
        transcoder: &Transcoder,
        reading: Reading<'a>,
    ) -> (Reading<'a>, Result<Option<(Hls, bool)>, HlsError>) {
        let read = self.read_hls(tuner, transcoder, reading.hls).await;
        if let Err(err) = &read
            && self.falls_back(tuner, reading.hls, err).await
        {
            drop(reading);
            let own = Reading { inner: self, tuner: tuner.clone(), hls: None, kept: false };
            let read = self.read_hls(tuner, transcoder, None).await;
            return (own, read);
        }
        (reading, read)
    }

    /// Whether a read of the tuner's live channel of at most `hls` lines
    /// that failed with `err` reads the channel's own instead: a smaller one
    /// the transcoder can't make (its slots all busy, say), where the
    /// channel's own is made already, or the transcoder said just now it has
    /// no slot for one.
    async fn falls_back(&self, tuner: &Tuner, hls: Option<u32>, err: &HlsError) -> bool {
        let (Some(lines), HlsError::Transcoder(why)) = (hls, err) else { return false };
        let no_slot = tuner.had_no_slot(lines, self.now().saturating_sub(NO_SLOT_FOR));
        if !no_slot && !tuner.hls.lock().await.contains_key(&None) {
            return false;
        }
        tracing::info!(channel = %tuner.channel.id, "a {lines}p channel can't be made, so the channel's own is read: {why}");
        true
    }

    /// The tuner's live channel of at most `hls` lines was made (again)
    /// at `since`: its readers hold no more than came since. A later bound
    /// (the feed a session's tuner moved to) stays.
    pub(super) fn made_again(&self, tuner: &Tuner, hls: Option<u32>, since: Duration) {
        let mut state = self.state();
        for session in state.sessions.values_mut().filter(|s| s.tuner.id == tuner.id && s.hls == Some(hls)) {
            session.held_from = session.held_from.max(Some(since));
        }
    }

    /// One fewer session reads the tuner's live channel of at most `hls`
    /// lines: the last gone, that channel ends. The channel's own (`None`)
    /// stays while the tuner does.
    pub(super) fn let_go(&self, tuner: &Arc<Tuner>, hls: Option<u32>) {
        if let Some(lines) = hls
            && tuner.ask(lines, false) == 0
        {
            self.end_smaller(tuner, lines);
        }
    }

    /// Ends the tuner's live channel made smaller of at most `lines`, in
    /// the background, unless a session reads it again meanwhile.
    /// Ended on the transcoder that made it, connected now or not.
    fn end_smaller(&self, tuner: &Arc<Tuner>, lines: u32) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let tuner = tuner.clone();
        runtime.spawn(async move {
            let made = {
                let mut hls = tuner.hls.lock().await;
                if tuner.asking(lines) > 0 { None } else { hls.remove(&Some(lines)) }
            };
            if let Some(made) = made {
                end_live(&made.transcoder, &made.id).await;
            }
        });
    }

    /// Which of the tuner's live channels a session reads whose screen and
    /// network fit `fits` lines (`None`: any): the channel's own where they
    /// fit its picture (or one already made that makes all of it); else one
    /// of that many lines. The picture is known once a live channel of the
    /// tuner's has read it, waited for while one is made; till then, a
    /// screen's own size is asked for. A size the transcoder had no slot for
    /// a minute ago or less reads the channel's own.
    async fn hls_key(&self, tuner: &Tuner, fits: Option<u32>) -> Option<u32> {
        // Any screen reads the channel's own once it's made: nothing to wait for.
        if fits.is_none() && tuner.hls.lock().await.contains_key(&None) {
            return None;
        }
        // A smaller one the transcoder said just now it has no slot for:
        // the channel's own, rather than failing again.
        if fits.is_some_and(|lines| tuner.had_no_slot(lines, self.now().saturating_sub(NO_SLOT_FOR))) {
            return None;
        }
        match (fits, self.picture_awaited(tuner).await) {
            (Some(fits), Some(picture)) if i64::from(fits) < picture => Some(fits),
            // The channel's own where it's made, so all who see the whole
            // picture share one.
            (_, Some(picture)) => {
                let made = tuner.hls.lock().await;
                if made.contains_key(&None) {
                    None
                } else {
                    made.keys().copied().find(|made| made.is_some_and(|l| i64::from(l) >= picture)).flatten()
                }
            }
            (fits, None) => fits,
        }
    }

    /// The lines of the channel's picture, as one of the tuner's live
    /// channels read it (its own first): 0 for radio; none while none has.
    /// Kept on the tuner once known, till it moves to another feed.
    async fn picture(&self, tuner: &Tuner) -> Option<i64> {
        let moves = {
            let state = tuner.state();
            if let Some(picture) = state.picture {
                return Some(picture);
            }
            state.moves
        };
        let made: Vec<Hls> = {
            let hls = tuner.hls.lock().await;
            let mut made: Vec<_> = hls.iter().collect();
            made.sort_by_key(|(lines, _)| lines.is_some());
            made.into_iter().map(|(_, hls)| hls.clone()).collect()
        };
        for made in made {
            match made.transcoder.live_status(&made.id).await {
                Ok(status) => {
                    if let Some(picture) = status.plan.as_ref().and_then(picture_of) {
                        // Kept only where read of a channel made since the
                        // tuner last moved: one made before reads the feed
                        // before.
                        let mut state = tuner.state();
                        if state.moves == moves && made.moves == moves {
                            state.picture = Some(picture);
                        }
                        return Some(picture);
                    }
                }
                Err(err) => {
                    tracing::warn!(channel = %tuner.channel.id, "the transcoder's live channel can't be read: {err}");
                }
            }
        }
        None
    }

    /// The channel's picture, waited for a while ([`PICTURE_WAIT`]) where
    /// the tuner has a live channel made or being made, which reads it as
    /// its input comes: in a tuner's first seconds a second session would
    /// make a second channel where it could share the first's. None where
    /// it's still not known.
    async fn picture_awaited(&self, tuner: &Tuner) -> Option<i64> {
        let mut known = None;
        let wait = async {
            loop {
                known = self.picture(tuner).await;
                if known.is_some() {
                    return;
                }
                let making = !tuner.hls.lock().await.is_empty() || tuner.is_making();
                if !making || !tuner.is_live() {
                    return;
                }
                tokio::time::sleep(PICTURE_EVERY).await;
            }
        };
        let _ = tokio::time::timeout(PICTURE_WAIT, wait).await;
        known
    }

    /// The transcoder's live channel of a tuner of at most `smaller` lines
    /// (`None`: the channel's own, at its own size), made the first time,
    /// and whether it was made now; none where no session reads it any
    /// more.
    async fn read_hls(
        &self,
        tuner: &Arc<Tuner>,
        transcoder: &Transcoder,
        smaller: Option<u32>,
    ) -> Result<Option<(Hls, bool)>, HlsError> {
        // Made one at a time for each key; the map isn't held meanwhile,
        // so every other viewer's reads go on.
        let making = tuner.making(smaller);
        let _making = making.lock().await;
        // No session reads it any more (one asked for a smaller picture
        // meanwhile): none is made or handed out.
        if smaller.is_some_and(|lines| tuner.asking(lines) == 0) {
            return Ok(None);
        }
        if let Some(made) = tuner.hls.lock().await.get(&smaller) {
            return Ok(Some((made.clone(), false)));
        }
        // Never over a buffer no longer written: nothing would end it.
        if !tuner.is_live() {
            return Err(HlsError::Stopped);
        }
        if let Some(lines) = smaller
            && tuner.had_no_slot(lines, self.now().saturating_sub(NO_SLOT_FOR))
        {
            return Err(HlsError::Transcoder("every transcode slot was taken".into()));
        }
        let minutes = self.live.settings().await.map_or(5, |s| s.buffer_minutes);
        let request = transcoder_api::LiveRequest {
            label: Some(tuner.channel.name.clone()),
            max_height: smaller,
            window_seconds: Some(minutes.max(1) * 60),
            ..transcoder_api::LiveRequest::default()
        };
        // Made apart from the read, which may be dropped meanwhile (its
        // request canceled): one made for no one then is ended at once,
        // not left to the transcoder's idle stop.
        // It's sent as an [`Orphan`], so one never received is ended too.
        let (made_tx, made_rx) = tokio::sync::oneshot::channel();
        let making_on = transcoder.clone();
        tokio::spawn(async move {
            let created = making_on.create_live(&request).await;
            let _ = made_tx.send(created.map(|created| Orphan(Some((making_on, created.id)))));
        });
        // Ended should the read be dropped before it's kept.
        let orphan = made_rx
            .await
            .map_err(|_| HlsError::Transcoder("the live channel's making stopped".into()))?
            .map_err(|err| HlsError::Transcoder(err.to_string()))?;
        let created_id = orphan.id().to_owned();
        let mut hls = tuner.hls.lock().await;
        // The tuner stopped meanwhile, or the sessions that asked for a
        // smaller one ended: it goes.
        let unread = smaller.is_some_and(|lines| tuner.asking(lines) == 0);
        if !tuner.is_live() || unread {
            drop(hls);
            // Ended before another's made in its place.
            end_live(transcoder, &created_id).await;
            orphan.keep();
            // No one asking isn't a failure: the read finds none, as its session ended.
            return if unread { Ok(None) } else { Err(HlsError::Stopped) };
        }
        let reader = tuner.buffer.reader(From::Live);
        let input = futures_util::stream::unfold(reader, |mut r| async move { r.next().await.map(|item| (item, r)) });
        let (feeding, id) = (transcoder.clone(), created_id.clone());
        let (fed, context) = (tuner.clone(), self.context.clone());
        tokio::spawn(async move {
            // Ended by the tuner stopping, it's ended where the tuner is
            // taken away. Ended otherwise (the transcoder restarted, stopped
            // it idle, or FFmpeg stopped), the next HLS request makes another.
            if let Err(err) = feeding.feed_live(&id, input).await {
                tracing::info!(channel = %fed.channel.id, "a live channel's input to the transcoder ended: {err}");
                // A smaller one it had no slot for (they're taken as its
                // input's read): not made again a while. The answer saying
                // so can be lost, as the transcoder closes the connection
                // with the input unread (Windows drops what came before the
                // reset) or garbled: the channel's status says it too.
                if let Some(lines) = smaller {
                    let code = match err.code() {
                        Some(code) if code != "unknown" => Some(code.to_owned()),
                        _ => feeding.live_status(&id).await.ok().and_then(|status| status.error_code),
                    };
                    if code.as_deref() == Some("busy") {
                        fed.no_slot_for(lines, context.clock().elapsed());
                    }
                }
            }
            if fed.is_live() {
                let mut hls = fed.hls.lock().await;
                if hls.get(&smaller).is_some_and(|made| made.id == id) {
                    hls.remove(&smaller);
                    drop(hls);
                    end_live(&feeding, &id).await;
                }
            }
        });
        let moves = tuner.state().moves;
        let made = Hls { id: created_id, transcoder: transcoder.clone(), since: self.now(), moves };
        hls.insert(smaller, made.clone());
        orphan.keep();
        Ok(Some((made, true)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_is_taken_a_rung_down_the_ladder() {
        assert_eq!(
            [300, 480, 768, 900, 1080, 1350, 1600, 2160, 4320].map(rung),
            [480, 480, 720, 720, 1080, 1080, 1440, 2160, 4320]
        );
    }

    #[test]
    fn a_channels_picture_is_read_from_a_live_channels_plan() {
        let uhd = transcoder_api::LivePlan { height: Some(2160), video: "h264_nvenc".into(), ..Default::default() };
        assert_eq!(picture_of(&uhd), Some(2160));
        assert_eq!(picture_of(&transcoder_api::LivePlan { video: "copy".into(), ..uhd.clone() }), Some(2160));
        // Radio has none; a picture not read yet isn't known.
        assert_eq!(picture_of(&transcoder_api::LivePlan { video: "none".into(), ..uhd.clone() }), Some(0));
        assert_eq!(picture_of(&transcoder_api::LivePlan { height: None, ..uhd }), None);
    }
}
