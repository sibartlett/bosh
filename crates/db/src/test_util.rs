//! What tests, this crate's and others', can see of a database.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::Db;

/// How many are waiting for the writer.
#[derive(Clone, Debug, Default)]
pub(crate) struct Waiting(Arc<AtomicUsize>);

impl Waiting {
    /// Counts one more, until what's returned is dropped.
    pub(crate) fn one_more(&self) -> OneWaiting {
        self.0.fetch_add(1, Ordering::SeqCst);
        OneWaiting(self.clone())
    }
}

pub(crate) struct OneWaiting(Waiting);

impl Drop for OneWaiting {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Db {
    /// How many have asked for the writer ([`Db::write`]) and don't have it
    /// yet.
    ///
    /// A test that holds the writer learns from it that another change has
    /// done all it does before it writes, and can only wait, so what the
    /// test commits then comes exactly in between.
    pub fn waiting_to_write(&self) -> usize {
        self.waiting.0.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn those_waiting_for_the_writer_are_counted_until_they_have_it_or_give_up() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("bosh.db")).await.unwrap();
        let held = db.write().await.unwrap();
        assert_eq!(db.waiting_to_write(), 0, "one that has it isn't waiting");

        let mut second = Box::pin(db.write());
        let mut third = Box::pin(db.write());
        assert_eq!(db.waiting_to_write(), 0, "nor one that hasn't asked yet");
        for waiting in [&mut second, &mut third] {
            tokio::select! {
                biased;
                _ = waiting => panic!("the writer is held"),
                () = std::future::ready(()) => {}
            }
        }
        assert_eq!(db.clone().waiting_to_write(), 2, "the same from every clone");
        drop(third);
        assert_eq!(db.waiting_to_write(), 1);
        held.rollback().await.unwrap();
        let second = second.await.unwrap();
        assert_eq!(db.waiting_to_write(), 0);
        second.rollback().await.unwrap();
    }
}
