//! Holding a session just started. In one hold of the lock, its limits are
//! checked again, it takes on the play and the queue it carries on, and the
//! device's session before it ends, or is kept until this one plays.

use std::time::Duration;

use uuid::Uuid;

use super::access::Mark;
use super::counts::{conversions_limit, streams_limit};
use super::ending::{Ended, end, end_jobs, holder, lender};
use super::viewing;
use super::{
    PlayError, PlayRequest, Playback, Played, PlayedPart, PlayedQuality, PlayedSubtitles, SUBTITLES_FILE, Session,
    Stream, Who, hold_background, is_replaced,
};
use crate::decide::Delivery;
use crate::queue::Takeover;
use crate::transcoder::Transcoder;

/// A session kept while its replacement gets ready ends when that first
/// plays, or after this long.
const KEPT_FOR: Duration = Duration::from_secs(30);

/// Why a started session wasn't held.
pub(super) enum NotHeld {
    /// Refused: the streams or conversions limit.
    Refused(PlayError),
    /// The profile's limits changed after they were read: the session, to
    /// check against them again.
    LimitsChanged(Box<Session>),
}

/// Ends a started session's jobs when it's dropped before it's held: a
/// play its limits refuse, or one whose caller went meanwhile. In a task
/// of its own, as `discard`'s, so a caller gone doesn't leave them
/// running.
pub(super) struct Unheld(Option<(Transcoder, Vec<String>)>);

impl Unheld {
    pub(super) fn of(session: &Session) -> Self {
        match &session.stream {
            Stream::Hls { transcoder, jobs, .. } => Self(Some((transcoder.clone(), jobs.clone()))),
            Stream::Files(_) => Self(None),
        }
    }

    /// Held, or its jobs ended otherwise: nothing to do.
    fn held(&mut self) {
        self.0 = None;
    }
}

impl Drop for Unheld {
    fn drop(&mut self) {
        if let Some((transcoder, jobs)) = self.0.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move { end_jobs(&transcoder, &jobs).await });
        }
    }
}

impl Playback {
    /// Tells the listener a session started, with its queue.
    fn queue_changed_of(&self, session: Uuid) {
        if let Some(listener) = self.inner.queue_listener.get() {
            listener(session);
        }
    }

    /// Holds the started session, checking the limits again now that it's
    /// running: two requests at once may both have passed them.
    pub(super) async fn register(
        &self,
        who: Who,
        request: &PlayRequest,
        mut session: Session,
        from: Option<crate::queue::StartedFrom>,
        seen: Option<Mark<'_>>,
        unheld: &mut Unheld,
    ) -> Result<Played, NotHeld> {
        let replaces = request.replaces;
        let id = session.id;
        let conversions = self.conversion_limits();
        let mut played = Played {
            session: id,
            copy: session.copy,
            method: session.method,
            key: session.key.clone(),
            entry: match &session.stream {
                Stream::Files(files) => files.first().map(|f| f.name.clone()).unwrap_or_default(),
                Stream::Hls { .. } => "master.m3u8".to_owned(),
            },
            parts: session
                .parts
                .iter()
                .enumerate()
                .map(|(index, part)| PlayedPart {
                    file: match &session.stream {
                        Stream::Files(files) => files.get(index).map(|f| f.name.clone()),
                        Stream::Hls { .. } => None,
                    },
                    start_ms: part.start,
                    duration_ms: part.length,
                    output: part.output.clone(),
                    source: part.source.clone().filter(|_| session.parts.len() > 1),
                })
                .collect(),
            start_ms: session.position,
            duration_ms: session.duration,
            audio: None,
            reasons: Vec::new(),
            quality: PlayedQuality { chosen: session.chosen, playing: None, offered: Vec::new(), server_choice: None },
            adaptive: false,
            original_only: false,
            subtitles: session.subtitles.map(|s| PlayedSubtitles {
                track: s.track,
                delivery: s.delivery,
                theirs: s.theirs,
                file: (s.delivery == Delivery::Beside).then_some(SUBTITLES_FILE),
            }),
            subtitle_tracks: Vec::new(),
            beside: session.parts.first().map(|p| p.texts.iter().map(|t| t.track).collect()).unwrap_or_default(),
            output: None,
            queue_kept: None,
            previews: self.previews_of(&session.parts).await,
            markers: session.timeline.markers.clone(),
            chapters: session.timeline.chapters.clone(),
        };
        // Only an independent session takes over a queue. Synchronized
        // players have one already, held by their group.
        let with = if session.synchronized.is_none() { Some(self.in_file_of(session.copy).await) } else { None };
        let (hold, jobs) = match &session.stream {
            Stream::Files(_) => (self.inner.transcoders.current(), None),
            Stream::Hls { transcoder, jobs, .. } => (None, Some((transcoder.clone(), jobs.clone()))),
        };
        // Counted and started in one hold of the count Live TV shares, so a
        // channel starting meanwhile is counted here, or counts this.
        let counting = self.inner.counting.hold();
        let other = self.other_streams(who);
        let wall_ms = self.wall_ms();
        let ended: Result<Vec<Ended>, PlayError> = {
            let now = self.now();
            let mut state = self.state();
            // Limits changed since they were read, or are changing, in a
            // way that may touch it: nothing is done, so they're read again
            // before the device's session is ended.
            if seen.is_some_and(|seen| state.limits_changes.since(seen.at, who.profile, seen.libraries)) {
                drop(state);
                return Err(NotHeld::LimitsChanged(Box::new(session)));
            }
            // Checked again with the session running, in one look with
            // holding it: two requests at once may both have passed.
            let limits = streams_limit(
                &state,
                who,
                replaces,
                request.limits.streams,
                &other,
                session.synchronized.map(|b| b.group),
            )
            .and_then(|release| {
                if let Some(conversions) = conversions.filter(|_| session.method.is_stream()) {
                    conversions_limit(&state, who, replaces, session.method, conversions)?;
                }
                Ok(release)
            });
            match limits {
                Err(err) => Err(err),
                Ok(release) => {
                    if let Some(binding) = session.synchronized {
                        // A seek, leave or skip can race a slow converter. Recheck
                        // the reservation before replacing anything on the device.
                        if !binding.hold(&mut state, who, session.work, replaces, id) {
                            return Err(NotHeld::Refused(PlayError::Gone));
                        }
                    } else {
                        // An independent play also supersedes a preparation
                        // still waiting for the device's first request.
                        if state.newer_reservation(who, session.reserved_before_start)
                            || replaces
                                .and_then(|id| state.sessions.get(&id))
                                .is_some_and(|s| s.synchronized.is_some() && s.ended.is_none())
                        {
                            return Err(NotHeld::Refused(PlayError::Gone));
                        }
                        state.cancel_unloaded(who);
                    }
                    let mut ended = Vec::new();
                    if let Some(source) = release {
                        state.releasing_at_limit(source, who.profile);
                        let give_up: Vec<_> = state
                            .sessions
                            .values()
                            .filter(|s| s.ended.is_none() && s.profile == who.profile && s.queue_id() == source)
                            .map(|s| s.id)
                            .collect();
                        ended.extend(give_up.into_iter().filter_map(|id| end(&mut state, id, now)));
                    }
                    let named = [replaces, request.queued.queue_from, request.carries];
                    if let Some(viewing) = viewing::gone_on_with(&state, who, &session, named) {
                        session.viewing = viewing;
                    }
                    let replaced: Vec<Uuid> = state
                        .sessions
                        .values()
                        .filter(|s| s.ended.is_none() && is_replaced(s, who, replaces))
                        .map(|s| s.id)
                        .collect();
                    // The same work again on the device, or in the session
                    // it replaces or carries on: the same play, carried on.
                    // One already handed to a try that hasn't played yet and
                    // that this ends (the same title sent again twice) is
                    // carried on from all the same, rather than that try's
                    // older copy of it: that try writes nothing more.
                    let candidates: Vec<(&Session, Option<Uuid>)> = replaced
                        .iter()
                        .chain(request.carries.as_ref())
                        .filter_map(|old| state.sessions.get(old))
                        // The one it carries on may have ended just now to
                        // make room for it: carried on all the same.
                        .filter(|old| {
                            !state.transfers_history(old, &session)
                                && (old.ended.is_none() || (old.gave_way && Some(old.id) == request.carries))
                                && session.synchronized.is_none_or(|b| b.peer(&state, who.profile, old.id).is_none())
                                && !old.follower
                                && old.synchronized.is_none_or(|b| b.peer(&state, old.profile, old.id).is_none())
                                && old.profile == who.profile
                                && old.work == session.work
                        })
                        .filter_map(|old| match old.record.handed {
                            false => Some((old, None)),
                            // One this ends, or a cast's try the one named
                            // was handed to, which a newer one supersedes.
                            true => holder(&state, old)
                                .filter(|holder| replaced.contains(holder) || Some(old.id) == request.carries)
                                .map(|holder| (old, Some(holder))),
                        })
                        .collect();
                    let carried = candidates
                        .iter()
                        .filter(|(old, _)| !candidates.iter().any(|(_, holder)| *holder == Some(old.id)))
                        .max_by_key(|(old, _)| {
                            (Some(old.id) == replaces || Some(old.id) == request.carries, old.played)
                        })
                        .map(|(old, holder)| (old.id, *holder));
                    if let Some((old, holder)) = carried {
                        if let Some(holder) = holder.and_then(|holder| state.sessions.get_mut(&holder)) {
                            holder.record.handed = true;
                        }
                        // A try that hasn't played lends it on from the one
                        // that still plays it, should this one fail too.
                        let lender = state.sessions.get(&old).and_then(|old| lender(&state, old));
                        if let Some(old) = state.sessions.get_mut(&old) {
                            session.record = old.carried_record(now);
                            if old.ended.is_some() {
                                // Ended to make room for this one: it wrote
                                // the play's end itself, and this one writes
                                // it only once it plays.
                                session.record.waits = true;
                                session.record.dirty = false;
                            } else {
                                old.record.handed = true;
                            }
                        }
                        session.record.from = lender.or(session.record.from);
                    }
                    if let Some(with) = with {
                        // Its queue: the one moved to it, the one of the
                        // session it replaces, the device's own, or the one the
                        // device left for the profile (playback.md#the-queue).
                        // A queue moved to it picks a play up (a move to a cast).
                        let moved_here = request.queued.queue_from.is_some();
                        let from_sessions: Vec<Uuid> = request
                            .queued
                            .queue_from
                            .into_iter()
                            .chain(replaces)
                            .chain(replaced.iter().copied())
                            .collect();
                        let takeover = Takeover {
                            session: id,
                            profile: who.profile,
                            device: who.device,
                            kind: session.queue_kind,
                            work: session.work,
                            with,
                            entry_kind: session.entry_kind,
                            title: session.title.clone(),
                            duration_ms: session.duration,
                            access: request.limits.access.clone(),
                            entry: request.queued.entry,
                            from,
                            autoplayed: request.queued.autoplayed,
                            app: request.queued.app,
                            extra: session.extra,
                            at_ms: wall_ms,
                            anew: carried.is_none() && !moved_here && session.position < catalog::RESUME_AFTER_MS,
                            from_sessions,
                            waited_for: None,
                            pick_up_device: true,
                        };
                        if request.queued.once_plays {
                            state.queues.take_over_once_it_plays(takeover, now);
                        } else {
                            played.queue_kept = state.queues.take_over(takeover, now, || self.new_id());
                        }
                    }
                    let keep = request.keep_previous
                        && (session.synchronized.is_none()
                            || super::counts::fits_alongside(&state, session.method, conversions));
                    // Reassign a kept predecessor before ending the try
                    // that holds it, in either map iteration order.
                    let mut replaced = replaced;
                    if session.synchronized.is_some() {
                        replaced.sort_by_key(|id| Some(*id) == replaces);
                    }
                    for old in replaced {
                        // The one it replaces, on this device, plays on while
                        // this gets ready, as long as it was first kept for;
                        // its Automatic is this one's now.
                        match state.sessions.get_mut(&old) {
                            Some(kept)
                                if keep
                                    && (if session.synchronized.is_some() {
                                        // A retry retires the attempt but keeps
                                        // the original play and its deadline.
                                        Some(old) != replaces
                                    } else {
                                        Some(old) == replaces
                                    })
                                    && kept.device == who.device =>
                            {
                                let until = kept.kept.map_or(now + KEPT_FOR, |(_, until)| until);
                                // Its Automatic stays, unused, for a request
                                // that replaces it again once this one ended.
                                kept.kept = Some((id, until));
                                kept.change = None;
                            }
                            _ => {
                                if session.synchronized.is_some() && !keep && Some(old) != replaces {
                                    state.displacing_fallback(old);
                                }
                                ended.extend(end(&mut state, old, now));
                            }
                        }
                    }
                    if let Some(binding) = session.synchronized {
                        session.follower = binding.peer(&state, who.profile, id).is_some();
                    } else {
                        state.independent_writer(&session, now);
                    }
                    state.keys.insert(played.key.clone(), id);
                    state.sessions.insert(id, session);
                    // Held: its jobs are its session's to end now.
                    unheld.held();
                    Ok(ended)
                }
            }
        };
        drop(counting);
        let ended = match ended {
            Ok(ended) => ended,
            Err(err) => {
                unheld.held();
                if let Some((transcoder, jobs)) = jobs {
                    end_jobs(&transcoder, &jobs).await;
                }
                return Err(NotHeld::Refused(err));
            }
        };
        if let Some(transcoder) = hold {
            hold_background(transcoder);
        }
        for ended in ended {
            self.finish(ended).await;
        }
        self.queue_changed_of(id);
        Ok(played)
    }
}
