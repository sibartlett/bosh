//! How fast a client of the remote control socket may send
//! ([api.md](../../../../specs/api.md#remote-control)), and what's read of
//! a message refused for it.

use std::time::Duration;

use serde::Deserialize;

/// Messages a client may send in a burst, and a second after.
pub const BURST: f64 = 40.0;
const PER_SECOND: f64 = 20.0;
/// Messages refused for the pace before the socket is closed. Each refusal
/// counts one, and `REFUSALS_FORGIVEN` a second are taken off with time, so
/// a client that keeps on at more than a quarter past its pace gets there
/// (at twice its pace, in about seven seconds), and one that went over once
/// starts afresh after a quiet while.
const REFUSED_AT_MOST: f64 = 100.0;
const REFUSALS_FORGIVEN: f64 = 5.0;

/// How fast a client may send: a bucket of [`BURST`] refilled at
/// [`PER_SECOND`].
pub struct Pace {
    pub tokens: f64,
    pub at: Duration,
}

impl Pace {
    pub fn allows(&mut self, now: Duration) -> bool {
        let since = now.saturating_sub(self.at).as_secs_f64();
        self.at = now;
        self.tokens = (self.tokens + since * PER_SECOND).min(BURST);
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// Refusals for the pace, forgiven with time ([`REFUSED_AT_MOST`]).
#[derive(Default)]
pub struct Refusals {
    pub count: f64,
    at: Duration,
    /// Whether the last message was refused: only the first of a run of
    /// refusals is said, but for commands.
    pub refusing: bool,
}

impl Refusals {
    fn forgive(&mut self, now: Duration) {
        let since = now.saturating_sub(self.at).as_secs_f64();
        self.at = now;
        self.count = (self.count - since * REFUSALS_FORGIVEN).max(0.0);
    }

    pub fn allowed(&mut self, now: Duration) {
        self.forgive(now);
        self.refusing = false;
    }

    /// Counts a refusal: whether it's the first of a run, or `None` when
    /// it's one too many.
    pub fn refused(&mut self, now: Duration) -> Option<bool> {
        self.forgive(now);
        self.count += 1.0;
        if self.count >= REFUSED_AT_MOST {
            return None;
        }
        Some(!std::mem::replace(&mut self.refusing, true))
    }
}

/// A message's `type` and `id`, read without keeping the rest.
#[derive(Deserialize)]
struct Peek {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<u64>,
}

/// A command message's own `id`, read cheaply, if `text` is one that has it.
pub fn peek_command_id(text: &str) -> Option<u64> {
    let peek = serde_json::from_str::<Peek>(text).ok()?;
    if peek.kind.as_deref() == Some("command") { peek.id } else { None }
}
