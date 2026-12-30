//! Cutting off what's being sent: a session ended because its profile's
//! limits no longer let it through (accounts.md#limits) or its sign-in
//! ended (accounts.md#what-ends-with-a-sign-in) stops the files still being sent for it,
//! rather than let them run to their end.

use std::collections::{HashMap, HashSet};
use std::io;
use std::sync::{Mutex, MutexGuard, PoisonError};

use bytes::Bytes;
use futures_util::stream::BoxStream;
use tokio::sync::watch;
use uuid::Uuid;

use super::ending::{Ended, end, end_jobs};
use super::{Playback, Sending, Session};
use crate::live::LiveChange;

/// Whether a file being sent was cut off: its session was ended by its
/// profile's limits, an administrator or its sign-in's end. Other ends
/// leave a response already being sent to run on.
#[derive(Clone)]
pub struct Cut(watch::Receiver<bool>);

impl Cut {
    /// One never cut off.
    pub fn never() -> Self {
        Self(watch::channel(false).1)
    }

    pub(super) fn of(cut: &watch::Sender<bool>) -> Self {
        Self(cut.subscribe())
    }

    /// `body`, ending in an error once its session is cut off, so a
    /// response being sent stops short rather than run to its end.
    pub fn guard<S>(self, body: S) -> BoxStream<'static, Result<Bytes, io::Error>>
    where
        S: futures_util::Stream<Item = Result<Bytes, io::Error>> + Send + 'static,
    {
        use futures_util::StreamExt;
        let body = body.boxed();
        Box::pin(futures_util::stream::unfold((body, Some(self.0)), |(mut body, cut)| async move {
            let Some(mut cut) = cut else {
                return body.next().await.map(|item| (item, (body, None)));
            };
            // `Ok`: the body's next; `Err`: the watch ended, cut off or not.
            let next = tokio::select! {
                biased;
                ended = cut.wait_for(|cut| *cut) => Err(ended.is_ok()),
                item = body.next() => Ok(item),
            };
            let ended = match next {
                Ok(item) => return item.map(|item| (item, (body, Some(cut)))),
                Err(ended) => ended,
            };
            if ended {
                let rest: BoxStream<'static, Result<Bytes, io::Error>> = Box::pin(futures_util::stream::empty());
                return Some((Err(io::Error::other("what was being sent was ended")), (rest, None)));
            }
            // The session is forgotten without being cut off: it runs on.
            body.next().await.map(|item| (item, (body, None)))
        }))
    }
}

/// Files being sent outside a session (a converted download's), by the
/// sign-in each is sent to, so its end cuts them off.
#[derive(Default)]
pub struct SentTo(Mutex<HashMap<Uuid, watch::Sender<bool>>>);

impl SentTo {
    fn sending(&self) -> MutexGuard<'_, HashMap<Uuid, watch::Sender<bool>>> {
        let mut sending = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        sending.retain(|_, cut| cut.receiver_count() > 0);
        sending
    }

    /// What cuts off a file sent to `sign_in`. Taken before the sign-in is
    /// checked, so its end meanwhile isn't missed.
    pub fn to(&self, sign_in: Uuid) -> Cut {
        Cut::of(self.sending().entry(sign_in).or_insert_with(|| watch::Sender::new(false)))
    }

    /// The sign-ins files are being sent to.
    pub fn sign_ins(&self) -> HashSet<Uuid> {
        self.sending().keys().copied().collect()
    }

    /// Stops the files being sent to `over`, sign-ins that ended.
    pub fn end(&self, over: &HashSet<Uuid>) {
        self.sending().retain(|sign_in, cut| {
            let ended = over.contains(sign_in);
            if ended {
                cut.send_replace(true);
            }
            !ended
        });
    }
}

impl Playback {
    /// The sign-ins something plays with, or that a session's file is still
    /// being sent to.
    pub fn sign_ins(&self) -> HashSet<Uuid> {
        let state = self.state();
        let sessions = state.sessions.values().filter(|s| !*s.cut.borrow()).filter_map(|s| s.shown.client.sign_in);
        sessions
            .chain(state.slots.values().filter_map(|s| s.sign_in))
            .chain(state.sending.iter().filter(|s| s.running()).filter_map(|s| s.sign_in))
            .collect()
    }

    /// Ends what plays with `over`, sign-ins that ended, writing its
    /// progress, and stops its files being sent, of sessions ended before
    /// too. How many ended.
    pub fn end_signed_out(&self, over: &HashSet<Uuid>) -> usize {
        let theirs = |sign_in: Option<Uuid>| sign_in.is_some_and(|id| over.contains(&id));
        // A reserved place may not have opened a stream yet.
        {
            let mut state = self.state();
            let pending: Vec<_> = state
                .slots
                .iter()
                .filter(|(_, s)| s.session.is_none() && theirs(s.sign_in))
                .map(|(ticket, _)| *ticket)
                .collect();
            for ticket in pending {
                state.remove_player(ticket);
            }
        }
        self.cut_short(|s| theirs(s.shown.client.sign_in), |s| theirs(s.sign_in))
    }

    /// Ends the sessions `sessions` picks, those ended already too, and
    /// stops their files being sent, with those `sending` picks of sessions
    /// forgotten. How many ended now.
    pub(super) fn cut_short(&self, sessions: impl Fn(&Session) -> bool, sending: impl Fn(&Sending) -> bool) -> usize {
        let ended: Vec<Ended> = {
            let now = self.now();
            let mut state = self.state();
            for sent in state.sending.iter().filter(|s| sending(s)) {
                sent.cut.send_replace(true);
            }
            state.sending.retain(Sending::running);
            let theirs = state.sessions.values().filter(|s| sessions(s));
            let cut = |s: &Session| {
                s.cut.send_replace(true);
                s.id
            };
            let theirs: Vec<Uuid> = theirs.map(cut).collect();
            theirs.iter().filter_map(|id| end(&mut state, *id, now)).collect()
        };
        let count = ended.len();
        // In a task of its own, as `discard`: a caller gone meanwhile
        // doesn't leave positions unwritten or jobs running.
        let this = self.clone();
        tokio::spawn(async move {
            let mut jobs = Vec::new();
            for ended in ended {
                let _ = this.inner.changes.send(LiveChange::Ended { session: ended.id, profile: ended.profile });
                this.write_now(ended.id).await;
                jobs.extend(ended.jobs);
            }
            futures_util::future::join_all(jobs.iter().map(|(transcoder, jobs)| end_jobs(transcoder, jobs))).await;
        });
        count
    }
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt;

    use super::*;

    #[tokio::test]
    async fn a_file_sent_to_a_sign_in_stops_as_it_ends() {
        let sent = SentTo::default();
        let (gone, stays) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let chunks = || futures_util::stream::repeat_with(|| Ok(Bytes::from_static(b"chunk")));
        let (mut one, mut two) = (sent.to(gone).guard(chunks()), sent.to(gone).guard(chunks()));
        let mut other = sent.to(stays).guard(chunks());
        assert_eq!(sent.sign_ins(), HashSet::from([gone, stays]));
        assert!(one.next().await.unwrap().is_ok() && two.next().await.unwrap().is_ok());
        sent.end(&HashSet::from([gone]));
        for cut in [&mut one, &mut two] {
            assert!(cut.next().await.unwrap().is_err());
            assert!(cut.next().await.is_none());
        }
        assert!(other.next().await.unwrap().is_ok());
        assert_eq!(sent.sign_ins(), HashSet::from([stays]));
        drop(other);
        assert!(sent.sign_ins().is_empty(), "sent whole or given up");
    }
}
