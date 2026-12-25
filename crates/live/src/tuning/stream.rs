//! What reads a tuner's buffer as it comes: a viewer's raw stream, and a
//! recording.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use bytes::Bytes;
use playback::{LiveChange, PlayState};
use tokio::sync::watch;
use uuid::Uuid;

use super::buffer::{From, Reader};
use super::connections::Holder;
use super::tuner::Tuner;
use super::{Delivery, Gone, Inner, TuneError, Tuning, gone_by_key, same_key};

impl Tuning {
    /// The raw stream of the session with `key`, from live or `behind`
    /// milliseconds behind it. Reading it keeps the session; each read
    /// counts apart (a TV's player opens it twice as it starts, and keeps
    /// either), and every one ends as the session does.
    pub fn stream(&self, key: &str, behind_ms: Option<u64>) -> Result<LiveStream, Gone> {
        let inner = &self.0;
        let mut state = inner.state();
        let now = inner.now();
        let Some(session) = state.sessions.values_mut().find(|s| same_key(&s.key, key)) else {
            return Err(gone_by_key(&state, key));
        };
        session.readers += 1;
        session.last_seen = now;
        session.last_read = now;
        // Streams take no sign-in: what's sent counts for the session's
        // profile and device (Activity's network).
        playback::traffic::name(session.viewer.profile, || Some(playback::traffic::Device::from(&session.client)));
        if session.state != PlayState::Playing {
            session.state = PlayState::Playing;
            let _ = inner.changes.send(LiveChange::Changed { session: session.id, profile: session.viewer.profile });
        }
        let from = match behind_ms {
            Some(ms) if ms > 0 => From::Behind(ms),
            _ => From::Live,
        };
        let reader = session.tuner.buffer.reader(from);
        session.position.store(reader.position(), Ordering::Relaxed);
        Ok(LiveStream {
            reader,
            ended: session.ends.subscribe(),
            guard: ReadGuard { inner: self.0.clone(), session: session.id, position: session.position.clone() },
        })
    }

    /// Claims a connection for a local recording of `channel` (wave 3's
    /// hook): it comes before every viewer, and is never taken over. A
    /// local viewer's connection is taken when no other is free, its
    /// viewers told. Held while the claim is.
    pub async fn record(&self, channel: Uuid) -> Result<Recording, TuneError> {
        let inner = &self.0;
        let row = inner.live.channel_row(channel).await?.ok_or(TuneError::NotFound)?;
        let (tuner, _joining) = inner.tuner_with(&row, Holder::LocalRecording, None, None).await?;
        *inner.state().recordings.entry(tuner.id).or_default() += 1;
        let reader = tuner.buffer.reader(From::Live);
        Ok(Recording { inner: inner.clone(), tuner, reader: Some(reader) })
    }
}

/// A raw stream being read: dropped, its session's reader closes.
pub struct LiveStream {
    reader: Reader,
    /// Closed as its session ends.
    ended: watch::Receiver<()>,
    guard: ReadGuard,
}

impl LiveStream {
    /// The next bytes; `None` once the tuner stopped and everything was
    /// read, or once its session ended.
    pub async fn next(&mut self) -> Option<std::io::Result<Bytes>> {
        // Nothing is ever sent: only its session going wakes this.
        let next = tokio::select! {
            biased;
            _ = self.ended.changed() => None,
            next = self.reader.next() => next,
        };
        self.guard.position.store(self.reader.position(), Ordering::Relaxed);
        next
    }

    /// As a stream of bytes, for a response's body.
    pub fn into_stream(self) -> impl futures_util::Stream<Item = std::io::Result<Bytes>> + Send + 'static {
        futures_util::stream::unfold(self, |mut stream| async move { stream.next().await.map(|item| (item, stream)) })
    }
}

struct ReadGuard {
    inner: Arc<Inner>,
    session: Uuid,
    position: Arc<AtomicU64>,
}

impl Drop for ReadGuard {
    fn drop(&mut self) {
        let now = self.inner.now();
        let mut state = self.inner.state();
        if let Some(session) = state.sessions.get_mut(&self.session) {
            session.readers = session.readers.saturating_sub(1);
            session.last_seen = now;
            session.last_read = now;
            if session.readers == 0 && session.delivery == Delivery::Ts && session.state != PlayState::Paused {
                session.state = PlayState::Paused;
                let _ = self
                    .inner
                    .changes
                    .send(LiveChange::Changed { session: session.id, profile: session.viewer.profile });
            }
        }
    }
}

/// A connection held for a local recording (wave 3). Dropped, it lets the
/// connection go, as a viewer leaving does.
pub struct Recording {
    inner: Arc<Inner>,
    tuner: Arc<Tuner>,
    reader: Option<Reader>,
}

impl Recording {
    /// The channel's stream, from live.
    pub async fn next(&mut self) -> Option<std::io::Result<Bytes>> {
        match &mut self.reader {
            Some(reader) => reader.next().await,
            None => None,
        }
    }

    pub fn connection(&self) -> Uuid {
        self.tuner.id
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.reader = None;
        let now = self.inner.now();
        let mut state = self.inner.state();
        if let Some(count) = state.recordings.get_mut(&self.tuner.id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.recordings.remove(&self.tuner.id);
            }
        }
        self.tuner.state().last_activity = now;
    }
}
