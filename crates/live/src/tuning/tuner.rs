// The pull's shape, its attempts and its stall from Pley's apps/server/src/livetv/tuner.rs,
// Copyright (c) 2026 the Pley authors.
//! A tuner: one running pull of a channel's feed, which every viewer of it
//! shares, writing what comes into its pause buffer. A connection that
//! breaks is made again a few times; a feed that keeps failing, or that
//! the provider refuses, gives way to the channel's next feed, written on
//! after it in the same buffer, so viewers keep their place.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use futures_util::StreamExt;
use live_api::{LiveError, LiveProvider, Place};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

use super::Inner;
use super::buffer::{Buffer, Writer};
use super::feeds::{ChannelRow, FeedRow};

/// Bytes after which a connection counts as having worked: its failures
/// start again from 0. One served as HLS did with any segment new to the
/// tuner ([`Place`]).
const WORKED_BYTES: u64 = 4 << 20;

/// A tuner's channel, and the feeds it may pull.
pub(crate) struct Tuner {
    pub id: Uuid,
    pub channel: ChannelRow,
    pub feeds: Vec<FeedRow>,
    pub buffer: Arc<Buffer>,
    pub state: Mutex<TunerState>,
    pub stop: watch::Sender<bool>,
    /// Breaks the connection: the sweep found it stalled.
    pub kick: Notify,
    /// Moves to `switch_to`: a permit with nothing to move to is let be.
    pub switch: Notify,
    /// The pull ended: its connection closed.
    pub done: watch::Sender<bool>,
    /// The transcoder's live channels, once an HLS viewer came, by the
    /// most lines they make: `None` is the channel's own, at its own size;
    /// smaller ones are for viewers whose screen or network fits less, or
    /// whose player asked ([`super::Tuning::smaller`]).
    pub hls: tokio::sync::Mutex<std::collections::HashMap<Option<u32>, Hls>>,
    /// One making each of those at a time, by the same key: the others'
    /// reads go on meanwhile.
    pub making: Mutex<std::collections::HashMap<Option<u32>, Arc<tokio::sync::Mutex<()>>>>,
    /// The sessions reading a smaller picture, by its lines: its channel
    /// ends with the last of them.
    pub asked: Mutex<std::collections::HashMap<u32, usize>>,
    /// When the transcoder last had no slot for a smaller picture, by its
    /// lines.
    pub no_slot: Mutex<std::collections::HashMap<u32, Duration>>,
}

/// A live channel the transcoder makes of a tuner's buffer.
#[derive(Debug, Clone)]
pub(crate) struct Hls {
    pub id: String,
    /// The transcoder that makes it: it's ended there, whether or not it's
    /// the one connected now.
    pub transcoder: playback::Transcoder,
    /// When it was made, by the clock's elapsed time: it holds what came
    /// since.
    pub since: std::time::Duration,
    /// How often the tuner had moved to another feed when it was made
    /// ([`TunerState::moves`]): the picture it reads is of that feed.
    pub moves: u64,
}

pub(crate) struct TunerState {
    /// The feed pulled now, by its place in `feeds`, and its provider.
    pub feed: usize,
    pub provider: Arc<dyn LiveProvider>,
    pub provider_name: String,
    /// Feeds left for another since it started, by place, and when. One is
    /// moved to again only where another still played a
    /// [`Timings::retry_every`](super::Timings) after, so feeds that don't
    /// last can't take turns without end.
    pub left: BTreeMap<usize, Duration>,
    /// When a feed last played: something of it came.
    pub last_played: Duration,
    pub connected: bool,
    pub failing_over: bool,
    /// Every feed failed: it ended.
    pub offline: bool,
    pub ended: bool,
    pub error: Option<String>,
    pub bytes_in: u64,
    /// When the provider last sent, or was last asked.
    pub last_byte: Duration,
    /// When a viewer last read or reported.
    pub last_activity: Duration,
    /// Bytes counted at the start of the rate's window, and the last rate.
    pub rate: (Duration, u64, u64),
    /// The feed the tuner was just moved to (`feed`), still to connect to:
    /// its own smaller picture for a player that can't decode the one
    /// pulled ([`super::Tuning::smaller`]). The pull leaves the connection
    /// it reads and clears it as it starts on the new one.
    pub switch_to: Option<usize>,
    /// The provider of the feed it was moved off, whose connection the pull
    /// still holds until it leaves it: counted as held there till then.
    pub leaving: Option<Uuid>,
    /// The lines of the channel's picture, once one of its live channels
    /// read it ([`super::Inner::picture`]): asked again once it moves to
    /// another feed.
    pub picture: Option<i64>,
    /// How often it moved to another feed: a picture read before a move
    /// isn't kept after it.
    pub moves: u64,
    /// None of its feeds plays, and it waits for those that weren't there
    /// ([`Missing`]), or asks for one again.
    pub not_there: bool,
    /// A viewer waited for its first bytes as long as one does, and heard
    /// that it's not there.
    pub waited_out: bool,
}

impl TunerState {
    /// It moves to the feed at `index`: the picture is read again.
    pub fn moved_to(&mut self, index: usize) {
        self.feed = index;
        self.picture = None;
        self.moves += 1;
    }
}

impl Tuner {
    /// The lock making its live channel of at most `smaller` lines.
    pub fn making(&self, smaller: Option<u32>) -> Arc<tokio::sync::Mutex<()>> {
        self.making.lock().unwrap_or_else(PoisonError::into_inner).entry(smaller).or_default().clone()
    }

    /// The transcoder had no slot for a picture of at most `lines` at `at`.
    pub fn no_slot_for(&self, lines: u32, at: Duration) {
        self.no_slot.lock().unwrap_or_else(PoisonError::into_inner).insert(lines, at);
    }

    /// Whether the transcoder had no slot for a picture of at most `lines`
    /// since `since`.
    pub fn had_no_slot(&self, lines: u32, since: Duration) -> bool {
        self.no_slot.lock().unwrap_or_else(PoisonError::into_inner).get(&lines).is_some_and(|at| *at >= since)
    }

    /// Whether one of its live channels is being made.
    pub fn is_making(&self) -> bool {
        self.making.lock().unwrap_or_else(PoisonError::into_inner).values().any(|m| m.try_lock().is_err())
    }

    /// The sessions reading a picture of at most `lines` now.
    pub fn asking(&self, lines: u32) -> usize {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).get(&lines).copied().unwrap_or(0)
    }

    /// One more session reads `lines` (`more`), or one fewer: how many now.
    pub fn ask(&self, lines: u32, more: bool) -> usize {
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        let count = asked.entry(lines).or_default();
        *count = if more { *count + 1 } else { count.saturating_sub(1) };
        let now = *count;
        if now == 0 {
            asked.remove(&lines);
        }
        now
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, TunerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // The stop is read before the state is locked, never while it is: one
    // lock is held at a time.
    pub fn is_live(&self) -> bool {
        let stopped = *self.stop.borrow();
        !stopped && !self.state().ended
    }

    /// Whether it holds a connection of `provider`'s: its feed's, or the one
    /// it was just moved off and hasn't let go yet.
    pub fn holds(&self, provider: Uuid) -> bool {
        let stopped = *self.stop.borrow();
        let state = self.state();
        !state.ended && !stopped && (self.feeds[state.feed].provider == provider || state.leaving == Some(provider))
    }

    /// Stops the pull; the sweep, or whoever stopped it, takes it away.
    pub fn halt(&self) {
        self.stop.send_replace(true);
    }

    /// What the provider sends, kbit/s, of late.
    pub fn kbps(&self, now: Duration) -> u64 {
        let mut state = self.state();
        let (since, at_start, last) = state.rate;
        let elapsed = now.saturating_sub(since).as_secs_f64();
        let sent = state.bytes_in.saturating_sub(at_start) as f64;
        if elapsed >= 10.0 {
            let rate = (sent * 8.0 / 1000.0 / elapsed) as u64;
            state.rate = (now, state.bytes_in, rate);
            rate
        } else if last == 0 && elapsed > 1.0 {
            (sent * 8.0 / 1000.0 / elapsed) as u64
        } else {
            last
        }
    }
}

/// How an attempt at the feed ended.
enum Outcome {
    /// The tuner was stopped.
    Stopped,
    /// The provider has no connection free, or refused the account: the
    /// next feed, at once.
    Refused(LiveError),
    /// The feed isn't there: the next feed, at once.
    NotFound,
    /// Its playlist isn't there yet: the next feed, at once, and this one
    /// again if none plays ([`Missing`]).
    NotYet,
    /// It broke, ended or stalled: tried again, a few times.
    Broke(String),
    /// The pause buffer can't be written: no feed would play, and none is
    /// to blame.
    Failed,
    /// Asked to move to another feed (`switch_to`).
    Switch,
}

/// What came of the feed pulled now since it was chosen.
#[derive(Default)]
struct Progress {
    /// Connections that failed in a row.
    failures: u32,
    /// It sent something.
    played: bool,
    /// How far it was read, where it's served as HLS: the next connection
    /// goes on from there.
    place: Place,
}

/// Feeds that weren't there when asked for, but may be soon: a playlist an
/// encoder has still to write, or one that played until now. They're tried
/// again, a few times, once the channel has no other.
#[derive(Default)]
struct Missing {
    /// Each by its place.
    feeds: BTreeMap<usize, Waited>,
    /// How often they were waited for.
    waits: u32,
}

/// What's known of a feed waited for.
#[derive(Default)]
struct Waited {
    /// It had played.
    played: bool,
    /// Its provider refused it since, or has no connection free to ask for
    /// it: whether it's there isn't known.
    unknown: bool,
}

impl Missing {
    /// How often they're waited for, at most.
    const WAITS: u32 = 5;

    fn add(&mut self, feed: usize, played: bool) {
        let known = self.feeds.entry(feed).or_default();
        known.played |= played;
        known.unknown = false;
    }

    /// Whether `feed` had played, and isn't there since.
    fn had_played(&self, feed: usize) -> bool {
        self.feeds.get(&feed).is_some_and(|known| known.played)
    }

    /// The wait before they're asked for again: `None` with none to ask
    /// for, or once they've had all their waits. 1, 2, then 3 s, with
    /// [`Timings`](super::Timings)' own backoff: 12 s in all, so a viewer
    /// waiting for the first bytes hears that none came.
    fn wait(&mut self, backoff: Duration) -> Option<Duration> {
        if self.feeds.is_empty() || self.waits == Self::WAITS {
            return None;
        }
        self.waits += 1;
        Some(backoff * (2 * self.waits).min(6))
    }
}

/// Pulls the tuner's feed while it lives, connecting again when it breaks
/// and moving on to the next feed when one fails.
pub(crate) async fn pull(inner: Arc<Inner>, tuner: Arc<Tuner>, mut writer: Writer) {
    let mut stop = tuner.stop.subscribe();
    let timings = inner.timings;
    let mut progress = Progress::default();
    let mut missing = Missing::default();
    // The feed those are of.
    let mut on = tuner.state().feed;
    'pull: loop {
        if *stop.borrow() {
            break;
        }
        let (index, provider) = {
            let mut state = tuner.state();
            // A connection starting: the one before it is closed, whatever
            // ended it. On the feed it was moved to, it isn't connected till
            // the new one sends.
            state.leaving = None;
            if state.switch_to == Some(state.feed) {
                state.switch_to = None;
                state.connected = false;
            }
            (state.feed, state.provider.clone())
        };
        if index != on {
            // Moved (`to_own_smaller`) as it read the other or waited, in the
            // same buffer at the same place, as a failover is; the feed it
            // left may be failed over to again.
            on = index;
            inner.tuner_changed(&tuner);
            writer.new_stream();
            progress = Progress::default();
            missing = Missing::default();
            tuner.state().not_there = false;
        }
        let feed = tuner.feeds[index].clone();
        let (before, came) = (tuner.state().bytes_in, progress.place.came());
        let outcome =
            attempt(&inner, &tuner, index, provider.as_ref(), &feed, &mut writer, &mut stop, &mut progress).await;
        // Moved meanwhile (`to_own_smaller`), whatever ended the connection
        // it read: to the new feed, as a new stream.
        let outcome = match outcome {
            Outcome::Refused(_) | Outcome::NotFound | Outcome::NotYet | Outcome::Broke(_)
                if moved_off(&tuner, index) =>
            {
                Outcome::Switch
            }
            outcome => outcome,
        };
        let got = tuner.state().bytes_in - before;
        if got >= WORKED_BYTES || progress.place.came() > came {
            progress.failures = 0;
            missing = Missing::default();
        }
        let why = match outcome {
            Outcome::Stopped => break,
            // Moved already (`to_own_smaller`).
            Outcome::Switch => continue,
            Outcome::Failed => {
                // Its viewers are told the channel can't be watched now.
                tuner.state().offline = true;
                break;
            }
            Outcome::Refused(err) => {
                tracing::info!(channel = %tuner.channel.id, "a live feed was refused: {err}");
                if let Some(known) = missing.feeds.get_mut(&index) {
                    known.unknown = true;
                }
                Some(err.to_string())
            }
            Outcome::NotFound | Outcome::NotYet => {
                tracing::info!(channel = %tuner.channel.id, "a live feed isn't there");
                if progress.played || missing.had_played(index) || matches!(outcome, Outcome::NotYet) {
                    missing.add(index, progress.played);
                } else {
                    missing.feeds.remove(&index);
                    inner.unplayable(&feed).await;
                }
                Some("the feed isn't there".to_owned())
            }
            Outcome::Broke(why) => {
                progress.failures += 1;
                tracing::info!(channel = %tuner.channel.id, attempt = progress.failures, "a live feed's connection broke: {why}");
                {
                    let mut state = tuner.state();
                    state.connected = false;
                    state.error = Some(why.clone());
                }
                if progress.failures < timings.attempts && !given_up_on(&inner, &tuner) {
                    let wait = timings.backoff * (1 << progress.failures.min(4));
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        _ = stop.changed() => break,
                    }
                    continue;
                }
                match missing.feeds.get_mut(&index) {
                    // Still waited for: said to be off once none is.
                    Some(known) => known.unknown = false,
                    None if !progress.played => inner.unplayable(&feed).await,
                    None => {}
                }
                Some(why)
            }
        };
        // The next feed of the channel, keeping the buffer.
        {
            let mut state = tuner.state();
            state.connected = false;
            state.failing_over = true;
            state.error = why;
            state.left.insert(index, inner.now());
        }
        inner.tuner_changed(&tuner);
        let mut moved = inner.next_feed(&tuner).await;
        while moved.is_none() {
            // Moved (`to_own_smaller`) as the next was looked for.
            if tuner.state().feed != index {
                continue 'pull;
            }
            let Some(wait) = missing.wait(timings.backoff) else { break };
            // Only the feed it's on: it goes on from its place, as one that
            // broke does.
            let same = missing.feeds.keys().all(|feed| *feed == index);
            if same {
                tuner.state().failing_over = false;
                inner.tuner_changed(&tuner);
            }
            tuner.state().not_there = true;
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                _ = stop.changed() => break 'pull,
            }
            // A viewer's wait ends the asking, however slow its provider is
            // to answer, unless another waits for it by now.
            if given_up_on(&inner, &tuner) {
                break;
            }
            if same || tuner.state().feed != index {
                continue 'pull;
            }
            tuner.state().left.retain(|feed, _| !missing.feeds.contains_key(feed));
            moved = inner.next_feed(&tuner).await;
            if moved.is_none() {
                missing.feeds.values_mut().for_each(|known| known.unknown = true);
            }
        }
        match moved {
            // `next_feed` moved the tuner to it.
            Some(()) => {
                tracing::info!(channel = %tuner.channel.id, "a live channel moves to another feed");
                {
                    let mut state = tuner.state();
                    on = state.feed;
                    state.not_there = missing.feeds.contains_key(&on);
                }
                writer.new_stream();
                progress = Progress::default();
            }
            None => {
                tracing::info!(channel = %tuner.channel.id, "every feed of a live channel failed");
                for (feed, _) in missing.feeds.iter().filter(|(_, known)| !known.played && !known.unknown) {
                    inner.unplayable(&tuner.feeds[*feed]).await;
                }
                tuner.state().offline = true;
                break;
            }
        }
    }
    {
        let mut state = tuner.state();
        state.ended = true;
        state.connected = false;
    }
    tuner.buffer.close();
    tuner.done.send_replace(true);
    inner.tuner_ended(&tuner);
    inner.take_away(&tuner).await;
}

/// Whether nothing came as long as a viewer waited, and no one waits since.
fn given_up_on(inner: &Inner, tuner: &Tuner) -> bool {
    let waited_out = {
        let state = tuner.state();
        state.waited_out && state.bytes_in == 0
    };
    waited_out && !inner.state().is_wanted(tuner.id)
}

/// Whether the tuner was moved to another feed than the one read, by its
/// place in `feeds`.
fn moved_off(tuner: &Tuner, index: usize) -> bool {
    let state = tuner.state();
    state.switch_to.is_some() && state.feed != index
}

#[expect(clippy::too_many_arguments, reason = "what one connection reads and where it writes")]
async fn attempt(
    inner: &Inner,
    tuner: &Tuner,
    index: usize,
    provider: &dyn LiveProvider,
    feed: &FeedRow,
    writer: &mut Writer,
    stop: &mut watch::Receiver<bool>,
    progress: &mut Progress,
) -> Outcome {
    tuner.state().last_byte = inner.now();
    let tuned = tokio::select! {
        tuned = tokio::time::timeout(inner.timings.tune_wait, provider.tune(&feed.feed, feed.quality, &progress.place)) => tuned,
        _ = stop.changed() => return Outcome::Stopped,
    };
    let tuned = match tuned {
        Err(_) => return Outcome::Broke("the provider didn't answer".into()),
        Ok(Err(LiveError::NotFound)) => return Outcome::NotFound,
        Ok(Err(LiveError::NotYet)) => return Outcome::NotYet,
        Ok(Err(err @ (LiveError::Limited | LiveError::Refused))) => return Outcome::Refused(err),
        Ok(Err(err)) => return Outcome::Broke(err.to_string()),
        Ok(Ok(tuned)) => tuned,
    };
    let Some(mut stream) = tuned.stream else { return Outcome::Broke("the provider gave no stream".into()) };
    // Held while the stream is read: dropped, the provider's connection
    // closes.
    let _lease = tuned.lease;
    if moved_off(tuner, index) {
        return Outcome::Switch;
    }
    writer.new_connection();
    tuner.state().last_byte = inner.now();
    loop {
        let chunk = tokio::select! {
            chunk = stream.next() => chunk,
            () = tuner.kick.notified() => {
                return Outcome::Broke(format!("the provider sent nothing for {} s", inner.timings.stall.as_secs()));
            }
            () = tuner.switch.notified() => {
                if moved_off(tuner, index) {
                    return Outcome::Switch;
                }
                continue;
            }
            _ = stop.changed() => return Outcome::Stopped,
        };
        match chunk {
            // A follower saying it's still there, between segments.
            Some(Ok(bytes)) if bytes.is_empty() => tuner.state().last_byte = inner.now(),
            Some(Ok(bytes)) => {
                if let Err(err) = writer.write(&bytes).await {
                    tracing::error!(channel = %tuner.channel.id, "the pause buffer can't be written: {err}");
                    return Outcome::Failed;
                }
                let first = !progress.played;
                {
                    let mut state = tuner.state();
                    state.bytes_in += bytes.len() as u64;
                    state.last_byte = inner.now();
                    state.last_played = state.last_byte;
                    state.connected = true;
                    state.failing_over = false;
                    state.error = None;
                }
                if first {
                    progress.played = true;
                    inner.played(feed).await;
                    inner.tuner_changed(tuner);
                }
            }
            // The playlist its own names.
            Some(Err(LiveError::NotYet)) => return Outcome::NotYet,
            Some(Err(err)) => return Outcome::Broke(err.to_string()),
            None => return Outcome::Broke("the provider ended the stream".into()),
        }
    }
}
