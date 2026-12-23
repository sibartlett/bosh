//! The one bounded pool of threads for work that holds a processor
//! ([practices.md](../../../specs/practices.md#rust)): hashing, resizing
//! pictures, parsing large files. It's apart from the async runtime's
//! threads, so that work never stalls requests, and sized to the processors
//! the server may use.
//!
//! Work runs in the order it came, so a short piece could wait behind long
//! ones (a scan's pictures) on a computer with few processors. What someone
//! waits for has turns of its own instead ([`CpuPool::run_soon`]).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use tokio::sync::{Semaphore, oneshot};

type Task = Box<dyn FnOnce() + Send + 'static>;

/// The pool. Cheap to clone; its threads end when the last clone goes.
#[derive(Clone)]
pub struct CpuPool {
    sender: Sender<Task>,
    threads: usize,
    /// [`CpuPool::run_soon`]'s turns, as many as the pool's threads.
    soon: Arc<Semaphore>,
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
        Self { sender, threads: started, soon: Arc::new(Semaphore::new(started.max(1))) }
    }

    /// A pool with a thread for each processor the server may use.
    pub fn for_this_computer() -> Self {
        Self::new(thread::available_parallelism().map_or(1, usize::from))
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Runs `f` on one of the pool's threads, and waits for its answer
    /// without holding an async thread. Given up on (dropped) while it
    /// waits for a thread, `f` never runs.
    pub async fn run<T, F>(&self, f: F) -> Result<T, CpuError>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        let task: Task = Box::new(move || {
            if tx.is_closed() {
                return;
            }
            // A panic ends this work only; the thread goes on to the next.
            if let Ok(answer) = catch_unwind(AssertUnwindSafe(f)) {
                let _ = tx.send(answer);
            }
        });
        self.sender.send(task).map_err(|_| CpuError)?;
        rx.await.map_err(|_| CpuError)
    }

    /// Runs `f`, short work someone's page waits for (a search, a library's
    /// order), without waiting behind what the pool's threads do: on a
    /// background thread, as many at once as the pool has threads. Given up
    /// on while it waits its turn, `f` never runs; once it runs, it holds
    /// its turn to the end.
    pub async fn run_soon<T, F>(&self, f: F) -> Result<T, CpuError>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let turn = self.soon.clone().acquire_owned().await.map_err(|_| CpuError)?;
        tokio::task::spawn_blocking(move || {
            let _turn = turn;
            f()
        })
        .await
        .map_err(|_| CpuError)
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
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use futures_util::FutureExt;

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
        #[allow(clippy::panic, reason = "the test is of a panic")]
        let panicked = pool.run_soon(|| panic!("on purpose")).await;
        assert!(panicked.is_err());
    }

    /// Holds the pool's thread, or its turn for work done soon, until the
    /// sender this gives is dropped.
    async fn hold(pool: &CpuPool, soon: bool) -> Sender<()> {
        let pool = pool.clone();
        let (release, held) = mpsc::channel::<()>();
        let (begins, begun) = oneshot::channel();
        let work = move || {
            let _ = begins.send(());
            let _ = held.recv();
        };
        tokio::spawn(async move { if soon { pool.run_soon(work).await } else { pool.run(work).await } });
        begun.await.unwrap();
        release
    }

    #[tokio::test]
    async fn work_someone_waits_for_doesnt_wait_behind_the_pools() {
        let pool = CpuPool::new(1);
        let _busy = hold(&pool, false).await;
        let answer = tokio::time::timeout(Duration::from_secs(20), pool.run_soon(|| 6 * 7)).await;
        assert_eq!(answer.expect("it waited behind the pool").unwrap(), 42);
    }

    #[tokio::test]
    async fn work_nobody_waits_for_any_more_never_runs() {
        let pool = CpuPool::new(1);
        let ran = Arc::new(AtomicBool::new(false));
        let runs = || {
            let ran = ran.clone();
            move || ran.store(true, Ordering::SeqCst)
        };

        let busy = hold(&pool, false).await;
        let mut waiting = Box::pin(pool.run(runs()));
        assert!((&mut waiting).now_or_never().is_none(), "it waits for the thread");
        drop(waiting);
        drop(busy);
        pool.run(|| ()).await.unwrap();
        assert!(!ran.load(Ordering::SeqCst), "the pool went past it");

        let busy = hold(&pool, true).await;
        let mut waiting = Box::pin(pool.run_soon(runs()));
        assert!((&mut waiting).now_or_never().is_none(), "it waits its turn");
        drop(waiting);
        drop(busy);
        pool.run_soon(|| ()).await.unwrap();
        assert!(!ran.load(Ordering::SeqCst), "its turn went to the next");
    }
}
