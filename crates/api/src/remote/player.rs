//! A player on the other end of the remote control socket, as a target
//! ([api.md](../../../../specs/api.md#remote-control)): the commands it's
//! sent, and what becomes of them.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use playback::downloads::OpenDevice;
use targets::{Command, Description, Reach, Reason, Sent, Target, TargetError, TargetState, Who};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

/// Commands a player is sent that it hasn't taken yet: more are refused.
pub const COMMANDS_QUEUED: usize = 16;
/// How long a player has to answer a command, unless
/// [`crate::Api::with_answer_window`] says otherwise.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// The share of that kept for the answer's way back: a player is told to
/// carry a command out only within the rest (`within_ms`). A fifth: one
/// second of five.
pub const ANSWER_ON_ITS_WAY_PART: u32 = 5;
/// How far when a browser was last used moves, in milliseconds, before
/// remotes are told: a minute.
const USED_TOLD_EVERY: i64 = 60_000;

/// A command waiting for its answer: whom to tell, when it was sent, and
/// whether it was passed on to the socket (so it may have been carried
/// out).
pub struct Wait {
    pub answer: oneshot::Sender<Result<(), TargetError>>,
    pub sent: Duration,
    pub passed: bool,
    pub starts: bool,
}

pub type Waiting = HashMap<u64, Wait>;

/// Who a socket's player is: its profile changes with its session's.
pub struct Owned {
    pub owner: Who,
    pub synchronization: Option<targets::SyncLink>,
    pub description: Description,
}

/// The server's own player on the other end of a socket, as a target.
pub struct SocketPlayer {
    pub owned: Mutex<Owned>,
    pub state: Mutex<TargetState>,
    /// Commands for the socket to pass on, by their number.
    pub commands: mpsc::Sender<(u64, Command)>,
    /// Another socket of the same tab announced the player in this one's
    /// place.
    pub replaced: tokio::sync::Notify,
    /// Asks the socket to ping its client, to learn it's still there.
    pub probe: tokio::sync::Notify,
    /// Told whenever a pong comes from the client.
    pub heard: tokio::sync::Notify,
    /// Its socket's loop ended: told once it has, and set.
    pub gone: tokio::sync::Notify,
    pub ended: std::sync::atomic::AtomicBool,
    /// The commands passed on and not answered yet, by their number.
    pub waiting: Mutex<Waiting>,
    pub next: AtomicU64,
    /// The server's clock, for when commands were sent.
    pub context: context::Context,
    /// How long it has to answer a command ([`ANSWER_WITHIN`]).
    pub answer_within: Duration,
    /// The registry owns its targets. Don't keep it alive through them.
    pub api: Coordinator,
    /// The browser it's a tab of ([`browser_id`]).
    pub browser: Uuid,
    /// That browser among its account's devices.
    pub device: targets::AccountDevice,
    /// When its tab was last focused or shown, on the server's clock in
    /// milliseconds since it started.
    pub focused: AtomicU64,
    /// When its browser was last used, in milliseconds since 1970.
    pub used: AtomicI64,
    /// When remotes were last told of its use, likewise.
    pub used_told: AtomicI64,
    /// Its tab, open while it's connected: its browser's record stays.
    pub _open: Option<OpenDevice>,
}

#[derive(Default)]
pub struct Coordinator(pub(super) std::sync::Weak<crate::Inner>);

impl SocketPlayer {
    pub fn waiting(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn link(&self) -> Option<targets::SyncLink> {
        self.owned().synchronization.clone()
    }

    pub fn owned(&self) -> std::sync::MutexGuard<'_, Owned> {
        self.owned.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How long the player may still carry out command `id`, which is
    /// noted as passed on to it; `None` once it may not, or it's no longer
    /// waited for, and then it isn't passed on. One it's too late for is
    /// answered so at once: it wasn't carried out.
    pub fn pass(&self, id: u64) -> Option<Duration> {
        let mut waiting = self.waiting();
        let wait = waiting.get_mut(&id)?;
        let since = self.context.clock().elapsed().saturating_sub(wait.sent);
        let window = self.answer_within;
        let left = window.saturating_sub(window / ANSWER_ON_ITS_WAY_PART).saturating_sub(since);
        if left.is_zero() {
            if let Some(wait) = waiting.remove(&id) {
                let _ = wait.answer.send(Err(TargetError::Because(Reason::TooLate)));
            }
            return None;
        }
        wait.passed = true;
        Some(left)
    }

    /// Its socket went: the commands waiting are answered, each as
    /// [`TargetError::Lost`] if it was passed on (it may have been carried
    /// out), else [`TargetError::Gone`].
    pub fn went(&self) {
        for (_, wait) in self.waiting().drain() {
            let _ = wait.answer.send(Err(if wait.passed { TargetError::Lost } else { TargetError::Gone }));
        }
    }

    /// The player is now `who`'s: commands sent as the profile before
    /// aren't answered, and what it played is no one's until it says.
    pub fn switch(&self, who: Who) -> Option<tokio::sync::watch::Receiver<Option<targets::SyncPlan>>> {
        let receiver = {
            let mut owned = self.owned();
            owned.owner = who;
            owned.description.profile = Some(who.profile);
            owned.synchronization.as_mut().map(|link| {
                let (plans, receiver) = tokio::sync::watch::channel(None);
                link.plans = plans;
                receiver
            })
        };
        // Commands waiting are answered: the player is another profile's
        // now. One it was passed may have been carried out all the same.
        for (_, wait) in self.waiting().drain() {
            let _ = wait.answer.send(Err(if wait.passed { TargetError::Switched } else { TargetError::OtherProfile }));
        }
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = TargetState::default();
        receiver
    }

    /// Its tab was focused or shown now; whether when its browser was
    /// last used moved enough to say ([`USED_TOLD_EVERY`]).
    pub fn focus(&self) -> bool {
        let now = u64::try_from(self.context.clock().elapsed().as_millis()).unwrap_or(u64::MAX);
        self.focused.store(now, Ordering::Relaxed);
        self.use_now()
    }

    /// Its browser was used now; whether that moved enough to say.
    pub fn use_now(&self) -> bool {
        let now = self.context.now_ms();
        self.used.store(now, Ordering::Relaxed);
        let told = self.used_told.load(Ordering::Relaxed);
        now - told >= USED_TOLD_EVERY
            && self.used_told.compare_exchange(told, now, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    }

    /// The player answered command `id`.
    pub fn answered(&self, id: u64, answer: Result<(), TargetError>) {
        if let Some(wait) = self.waiting().remove(&id) {
            let _ = wait.answer.send(answer);
        }
    }
}

impl Target for SocketPlayer {
    fn describe(&self) -> Description {
        self.owned().description.clone()
    }

    fn state(&self) -> TargetState {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn reach(&self, who: &Who) -> Reach {
        targets::player_reach(self.owned().owner, who)
    }

    fn synchronization(&self, who: &Who) -> Option<targets::SyncLink> {
        let owned = self.owned();
        owned.synchronization.clone().filter(|_| owned.owner == *who)
    }

    fn browser(&self) -> Option<Uuid> {
        Some(self.browser)
    }

    fn on(&self) -> Option<targets::AccountDevice> {
        Some(self.device)
    }

    fn focused(&self) -> u64 {
        self.focused.load(Ordering::Relaxed)
    }

    fn used(&self) -> Option<i64> {
        Some(self.used.load(Ordering::Relaxed)).filter(|&used| used > 0)
    }

    fn session(&self) -> Option<Uuid> {
        let (profile, device) = {
            let owned = self.owned();
            (owned.owner.profile, owned.description.device?)
        };
        self.api.0.upgrade()?.playback.get()?.remote_queue(profile, device)
    }

    fn replaced(&self) {
        // Its commands now go to the socket that replaced it; those it was
        // given are answered as if it went.
        if let (Some(state), Some(link)) = (self.api.0.upgrade(), self.link()) {
            crate::synchronized::browser::lost(&crate::AppState(state), &link, false);
        }
        self.went();
        self.replaced.notify_one();
    }

    fn answers(&self, within: Duration) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + '_>> {
        Box::pin(async move {
            let (heard, gone) = (self.heard.notified(), self.gone.notified());
            tokio::pin!(heard, gone);
            heard.as_mut().enable();
            gone.as_mut().enable();
            if self.ended.load(Ordering::SeqCst) {
                return false;
            }
            self.probe.notify_one();
            let answered = async {
                tokio::select! {
                    () = heard => true,
                    () = gone => false,
                }
            };
            tokio::time::timeout(within, answered).await.unwrap_or(false)
        })
    }

    fn send(&self, command: Command, from: Who) -> Sent<'_> {
        // Every remote uses this route, including clients outside the web
        // socket. Targets has checked reach and the requested capability.
        if let Some(inner) = self.api.0.upgrade()
            && let Some(answer) = crate::synchronized::remote(crate::AppState(inner), from, self.browser, &command)
        {
            return Box::pin(answer);
        }
        // The player plays as its own session's profile, which is the
        // sender's (targets::player_reach): its reports keep the progress.
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        let starts = matches!(command, Command::Play { .. });
        self.waiting().insert(id, Wait { answer, sent: self.context.clock().elapsed(), passed: false, starts });
        let queued = match self.commands.try_send((id, command)) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(TargetError::Busy),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(TargetError::Gone),
        };
        Box::pin(async move {
            if let Err(err) = queued {
                self.waiting().remove(&id);
                return Err(err);
            }
            match tokio::time::timeout(self.answer_within, answered).await {
                Ok(Ok(answer)) => answer,
                // Unanswered and dropped: it may have been passed on.
                Ok(Err(_)) => Err(TargetError::Lost),
                Err(_) => {
                    self.waiting().remove(&id);
                    Err(TargetError::NoAnswer)
                }
            }
        })
    }
}
