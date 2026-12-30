//! Playing a work asked for (playback.md#asking-to-play): its copies tried
//! in order until one starts, within the profile's limits.

use std::time::Duration;

use catalog::CopyToPlay;
use uuid::Uuid;

use super::access::{LimitsUnread, LimitsWait, NotWithin};
use super::asking::Subtitled;
use super::candidates::candidates;
use super::starting::NotStarted;
use super::{Limit, PlayError, PlayRequest, Playback, Played, REPORT_EVERY, SubtitleTrack, Unplayable, Who};
use crate::decide::Method;
use crate::reason::Reason;
use crate::subtitles;

/// Play requests a profile sends a second at most. Counted by profile, not
/// by the device the request names: a client chooses that.
const PLAYS_A_SECOND: usize = 10;
/// Profiles whose play requests are counted at most.
const PROFILES_AT_MOST: usize = 4096;

impl Playback {
    /// What a session was started from, with its title as `profile` sees
    /// it; `None` for one it doesn't see, which then starts nothing.
    pub(crate) async fn source_title(
        &self,
        profile: Uuid,
        access: &catalog::Access,
        source: crate::queue::SourceRef,
    ) -> Option<crate::queue::StartedFrom> {
        use crate::queue::SourceKind;
        let catalog = &self.inner.catalog;
        let title = match source.kind {
            SourceKind::Show => catalog
                .queue_titles(access, &[source.id])
                .await
                .ok()
                .and_then(|t| t.into_iter().find(|t| t.kind == "show"))
                .map(|t| t.title),
            SourceKind::Playlist => catalog
                .list_items(access, profile, catalog::ListKind::Playlist, source.id)
                .await
                .ok()
                .flatten()
                .map(|l| l.title),
            SourceKind::BoxSet => catalog
                .list_items(access, profile, catalog::ListKind::BoxSet, source.id)
                .await
                .ok()
                .flatten()
                .map(|l| l.title),
            SourceKind::Collection => catalog
                .list_items(access, profile, catalog::ListKind::Collection, source.id)
                .await
                .ok()
                .flatten()
                .map(|l| l.title),
        };
        title.map(|title| crate::queue::StartedFrom { source, title, named: true })
    }

    /// The show of the episode `work`, as [`Playback::source_title`] gives
    /// what a session was started from.
    pub(crate) async fn own_show(
        &self,
        profile: Uuid,
        access: &catalog::Access,
        work: Uuid,
    ) -> Option<crate::queue::StartedFrom> {
        let (_, id) = self.inner.catalog.parents(&[work]).await.ok()?.remove(&work)?;
        let show = crate::queue::SourceRef { kind: crate::queue::SourceKind::Show, id, at: None };
        let from = self.source_title(profile, access, show).await?;
        Some(crate::queue::StartedFrom { named: false, ..from })
    }

    /// Asks to play a work (playback.md#asking-to-play): chooses the copy,
    /// decides how it plays on the device, checks the limits, and starts
    /// its session, ending the device's previous one.
    pub async fn play(&self, who: Who, request: PlayRequest) -> Result<Played, PlayError> {
        self.count_play(who.profile)?;
        let reserved = self.state().reservation;
        self.play_counted(who, request, false, &LimitsWait::default(), None, reserved).await
    }

    /// [`Playback::play`], counted; `fell_back` when a copy it named was
    /// refused already, and the server chooses. It waits for changes to
    /// limits being made as `waits` lets it.
    pub(super) async fn play_counted(
        &self,
        who: Who,
        mut request: PlayRequest,
        fell_back: bool,
        waits: &LimitsWait,
        binding: Option<super::synchronized::Binding>,
        reserved: u64,
    ) -> Result<Played, PlayError> {
        let profile = request.profile.clone().bounded();
        let mut work =
            self.inner.catalog.work_to_play(&request.limits.access, request.work).await?.ok_or(PlayError::NotFound)?;
        // The request's limits were read before it; read again now, the
        // copies both reach are the ones it may play, so a change made
        // meanwhile refuses it before the device's session is ended.
        if let Some(now) = self.limits_now(who.profile).await.map_err(LimitsUnread::refused)? {
            let reached = self.inner.catalog.work_to_play(&now, request.work).await?.ok_or(PlayError::NotFound)?;
            let had = !work.copies.is_empty();
            work.copies.retain(|c| reached.copies.iter().any(|r| r.id == c.id));
            // A work with no copy at all answers as it would without
            // limits.
            if had && work.copies.is_empty() {
                return Err(PlayError::NotFound);
            }
        }
        // A copy asked for that's offline, or that the profile doesn't
        // reach (or that isn't one), leaves the copy to the server, which
        // says so: Play plays what it can. One out of reach answers as one
        // that isn't there, so nothing tells it apart. Only a file played
        // as it is keeps to the copy named, as an app fetches that copy's
        // file by its address: one that isn't there is `NotFound`, and one
        // offline can't play now.
        let mut fell_back = fell_back;
        if let Some(copy) = request.copy {
            let named = work.copies.iter().find(|c| c.id == copy);
            if request.direct_only {
                if named.is_none() {
                    return Err(PlayError::NotFound);
                }
            } else if !named.is_some_and(CopyToPlay::reachable) {
                request.copy = None;
                fell_back = true;
            }
        }
        let converter = self.converter();
        let asking = self.asking(who, &request).await;
        // The profile's audio and subtitle settings, read at once.
        let settings = self.inner.catalog.tracks_wanted(who.profile).await;
        let wanted = self.subtitles_wanted(who, &request, settings.subtitles).await;
        let wanted = Subtitled { replaced: self.replaced_subtitles(who, &request, &wanted), wanted };
        // Qualities below a copy convert its video; a profile whose limits
        // allow no conversion is offered none, so a quality the device
        // keeps doesn't take the Original from it.
        let can_convert =
            request.limits.conversion && self.inner.transcoders.current().is_some() && self.settings().convert_video;
        // Read even with a track asked for: a copy without it goes by them.
        let audio_languages = settings.audio.languages(work.original_language.as_deref());
        let mut candidates =
            candidates(&work, &request, &profile, converter, can_convert, &asking, &wanted, &audio_languages)?;
        if request.direct_only {
            let (direct, streamed): (Vec<_>, Vec<_>) =
                candidates.into_iter().partition(|c| c.decision.method == Method::Direct);
            if direct.is_empty() {
                let mut why: Vec<Reason> = Vec::new();
                for reason in streamed.iter().flat_map(|c| &c.decision.reasons) {
                    if !why.contains(reason) {
                        why.push(*reason);
                    }
                }
                return Err(PlayError::NotPlayable(why));
            }
            candidates = direct;
        }
        if !request.limits.conversion {
            let (direct, _): (Vec<_>, Vec<_>) =
                candidates.into_iter().partition(|c| c.decision.method == Method::Direct);
            if direct.is_empty() {
                return Err(PlayError::LimitReached { limit: Limit::NoConversion, sessions: Vec::new() });
            }
            candidates = direct;
        }
        self.check_streams(who, request.replaces, request.limits.streams, binding.map(|b| b.group))?;
        if self.begins_in_turn(who, &work, &request).await? {
            request.start_ms = Some(0);
        }
        let from = match request.queued.from {
            Some(from) => self.source_title(who.profile, &request.limits.access, from).await,
            None => None,
        };
        // Nothing named, or nothing it sees: an episode's own show carries
        // on after it (playback.md#the-queue). An app keeps its own queue.
        let from = match from {
            None if binding.is_none() && work.kind == "episode" && !request.queued.app => {
                self.own_show(who.profile, &request.limits.access, work.id).await
            }
            from => from,
        };
        let mut why = Unplayable::SourceUnreadable;
        let mut no_stream = None;
        // Once the limits read again refuse a copy: the copies they reach,
        // the only ones tried after it, and those started.
        let mut reached: Option<Vec<Uuid>> = None;
        let mut tried: Vec<Uuid> = Vec::new();
        // Once the transcoder can't start a stream, no other copy's stream
        // is asked of it: each may wait a minute. Copies played as they
        // are still are.
        let mut transcoder_failed = false;
        for candidate in candidates {
            if candidate.decision.method.is_stream() && transcoder_failed {
                continue;
            }
            if reached.as_ref().is_some_and(|r| !r.contains(&candidate.copy.id)) {
                continue;
            }
            // Considered, whether or not it starts.
            tried.push(candidate.copy.id);
            if candidate.decision.method.is_stream()
                && let Err(err) = self.check_conversions(who, request.replaces, candidate.decision.method)
            {
                keep_first_limit(&mut no_stream, err);
                continue;
            }
            match self.start(who, &work, &candidate, request.start_ms).await {
                Ok((mut started, adaptive, output)) => {
                    started.synchronized = binding;
                    started.reserved_before_start = reserved;
                    let (quality, mut reasons) = self.quality_of(&mut started, &candidate, &asking, &profile, adaptive);
                    if candidate.decision.subtitles.is_some() && started.subtitles.is_none() {
                        reasons.push(Reason::SubtitlesLeftOut);
                    }
                    if fell_back {
                        reasons.insert(0, Reason::CopyUnreachable);
                    }
                    started.network = request.address.and_then(|address| {
                        self.state().networks.as_ref().map(|n| n.id(who.profile, who.device, address))
                    });
                    let mut played = match self
                        .register_within_limits(who, &request, work.id, started, &from, waits)
                        .await
                    {
                        Ok(played) => played,
                        // Another copy the limits reach may still play.
                        Err(NotWithin::Refused(others)) if !others.is_empty() => {
                            tracing::debug!(copy = %candidate.copy.id, "a copy the limits no longer reach didn't start");
                            // A copy named was the only one asked: the
                            // server chooses among those they reach, as it
                            // does for one out of reach from the start.
                            if request.copy.is_some() && !request.direct_only {
                                let mut again = request.clone();
                                again.copy = None;
                                return Box::pin(self.play_counted(who, again, true, waits, binding, reserved)).await;
                            }
                            reached = Some(others);
                            continue;
                        }
                        Err(NotWithin::Refused(_)) => return Err(PlayError::NotFound),
                        Err(NotWithin::Fail(err)) => return Err(err),
                    };
                    self.asked(who, &asking).await;
                    self.subtitles_asked(who, &work, &request, &candidate).await;
                    played.audio = candidate.decision.audio;
                    played.reasons = reasons;
                    played.quality = quality;
                    played.adaptive = adaptive;
                    played.output = output;
                    played.subtitle_tracks = candidate
                        .media
                        .as_ref()
                        .map(|m| subtitles::tracks(m).map(SubtitleTrack::of).collect())
                        .unwrap_or_default();
                    self.shown(who, &request, &played, candidate.original_kbps);
                    return Ok(played);
                }
                Err(NotStarted::NextCopy(reason)) => {
                    tracing::debug!(copy = %candidate.copy.id, "a copy didn't start: {reason}");
                    why = reason;
                }
                Err(NotStarted::NoStream(err)) => {
                    transcoder_failed = true;
                    keep_first_limit(&mut no_stream, err);
                }
                Err(NotStarted::Fail(err)) => return Err(err),
            }
        }
        // A copy refused, and none of those the limits reach tried nor
        // held back by a limit: the work, as they read it now, has no copy
        // to play.
        if no_stream.is_none() && reached.is_some_and(|r| !tried.iter().any(|c| r.contains(c))) {
            return Err(PlayError::NotFound);
        }
        Err(no_stream.unwrap_or(PlayError::Unavailable(why)))
    }

    /// Counts a play request from `profile`: ten a second at most.
    pub(super) fn count_play(&self, profile: Uuid) -> Result<(), PlayError> {
        let now = self.now();
        let mut state = self.state();
        if state.plays.len() >= PROFILES_AT_MOST && !state.plays.contains_key(&profile) {
            state.plays.retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < REPORT_EVERY));
            if state.plays.len() >= PROFILES_AT_MOST {
                return Err(PlayError::TooMany);
            }
        }
        let times = state.plays.entry(profile).or_default();
        while times.front().is_some_and(|t| now.saturating_sub(*t) >= Duration::from_secs(1)) {
            times.pop_front();
        }
        if times.len() >= PLAYS_A_SECOND {
            return Err(PlayError::TooMany);
        }
        times.push_back(now);
        Ok(())
    }
}

/// Keeps why no stream started: a limit reached, which names the sessions
/// to stop, rather than a later copy's failure.
fn keep_first_limit(kept: &mut Option<PlayError>, err: PlayError) {
    if !matches!(kept, Some(PlayError::LimitReached { .. })) {
        *kept = Some(err);
    }
}
