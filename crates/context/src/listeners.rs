//! Telling other parts of a change, without losing any.

use std::sync::{Mutex, PoisonError};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Who's told of changes: scans' starts and ends, works matched, downloads
/// moved on. Each listener has its own queue, without a limit, so none
/// misses a change however far behind it falls: a missed end would leave a
/// scan running for good, or a client's list out of date.
pub struct Listeners<T>(Mutex<Vec<UnboundedSender<T>>>);

impl<T> Default for Listeners<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T: Clone> Listeners<T> {
    /// Tells every listener of `change`.
    pub fn send(&self, change: T) {
        // One that's gone is let go.
        self.0.lock().unwrap_or_else(PoisonError::into_inner).retain(|listener| listener.send(change.clone()).is_ok());
    }

    /// A new listener, told of each change from now on.
    pub fn listen(&self) -> UnboundedReceiver<T> {
        let (sender, receiver) = unbounded_channel();
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(sender);
        receiver
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listener_far_behind_misses_nothing() {
        let listeners = Listeners::default();
        let mut behind = listeners.listen();
        drop(listeners.listen());
        for n in 0..10_000 {
            listeners.send(n);
        }
        assert!((0..10_000).all(|n| behind.try_recv() == Ok(n)));
        assert!(behind.try_recv().is_err());
    }
}
