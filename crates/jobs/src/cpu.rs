//! The one bounded pool of threads for work that holds a processor
//! ([practices.md](../../../specs/practices.md#rust)): hashing, resizing
//! pictures, parsing large files. It's apart from the async runtime's
//! threads, so that work never stalls requests, and sized to the processors
//! the server may use.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use tokio::sync::oneshot;

type Task = Box<dyn FnOnce() + Send + 'static>;

/// The pool. Cheap to clone; its threads end when the last clone goes.
#[derive(Clone)]
pub struct CpuPool {
    sender: Sender<Task>,
    threads: usize,
}

/// The work panicked, or the pool's threads couldn't run it.
#[derive(Debug, thiserror::Error)]
#[error("the processor pool couldn't finish the work (it panicked, or the pool has stopped)")]
pub struct CpuError;

impl CpuPool {
    /// A pool of `threads` threads (at least one).
    pub fn new(threads: usize) -> Self {
        let threads = threads.max(1);
        let (sender, receiver) = mpsc::channel::<Task>();
        let receiver = Arc::new(Mutex::new(receiver));
        let mut started = 0;
        for n in 0..threads {
            let receiver = receiver.clone();
            match thread::Builder::new().name(format!("bosh-cpu-{n}")).spawn(move || work(&receiver)) {
                Ok(_) => started += 1,
                Err(err) => tracing::warn!("can't start processor pool thread {n}: {err}"),
            }
        }
        // Its size is the threads that started: the queue's processor
        // resource is as big as that.
        Self { sender, threads: started }
    }

    /// A pool with a thread for each processor the server may use.
    pub fn for_this_computer() -> Self {
        Self::new(thread::available_parallelism().map_or(1, usize::from))
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Runs `f` on one of the pool's threads, and waits for its answer
    /// without holding an async thread.
    pub async fn run<T, F>(&self, f: F) -> Result<T, CpuError>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        let task: Task = Box::new(move || {
            // A panic ends this work only; the thread goes on to the next.
            if let Ok(answer) = catch_unwind(AssertUnwindSafe(f)) {
                let _ = tx.send(answer);
            }
        });
        self.sender.send(task).map_err(|_| CpuError)?;
        rx.await.map_err(|_| CpuError)
    }
}

fn work(receiver: &Mutex<Receiver<Task>>) {
    loop {
        let task = receiver.lock().unwrap_or_else(PoisonError::into_inner).recv();
        match task {
            Ok(task) => task(),
            // Every sender is gone: the pool is.
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn work_runs_off_the_async_threads_and_a_panic_is_an_error() {
        let pool = CpuPool::new(2);
        let name = pool.run(|| thread::current().name().map(str::to_owned)).await.unwrap();
        assert!(name.is_some_and(|n| n.starts_with("bosh-cpu-")));
        #[allow(clippy::panic, reason = "the test is of a panic")]
        let panicked = pool.run(|| panic!("on purpose")).await;
        assert!(panicked.is_err());
        assert_eq!(pool.run(|| 2 + 2).await.unwrap(), 4, "the pool still works after a panic");
    }
}
