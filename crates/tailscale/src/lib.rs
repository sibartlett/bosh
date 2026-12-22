//! What the local `tailscaled` says of a connection, for finding a direct
//! path at home and for signing in on the
//! server's tailnet ([accounts.md](../../../specs/accounts.md#tailscale)):
//! its LocalAPI's `status` (this server's own node: its tailnet, its name
//! and its addresses) and `whois` (who a peer's address belongs to).
//!
//! It only reads: it asks `tailscaled`, and says what it answered as a
//! [`Who`]. Whether a request may ask at all (straight over the tailnet,
//! nothing in front of it) is the API's to decide, and linking and
//! sessions are the accounts'.
//!
//! The LocalAPI is found the way Tailscale's own clients find it, unless
//! the configuration names a socket: on Linux and the BSDs a Unix socket
//! (Synology's and QNAP's packages keep theirs elsewhere); on macOS the
//! open-source `tailscaled`'s socket, else the app's port on this computer
//! and its token; on Windows the service's named pipe.

mod local;
mod who;

#[cfg(any(test, feature = "test-util"))]
pub mod stub;

pub use local::{Endpoint, LocalApi};
pub use who::{Peer, PeerPath, Status, User, Who};

/// Why `tailscaled` couldn't be asked, or its answer read.
#[derive(Debug, thiserror::Error)]
pub enum TailscaleError {
    /// Its LocalAPI isn't there: Tailscale isn't on this computer, isn't
    /// running, or (in Docker) its socket isn't mounted.
    #[error("Tailscale's LocalAPI can't be reached at {at}: {why}")]
    Unreachable { at: String, why: String },
    /// It took too long to answer.
    #[error("Tailscale's LocalAPI at {0} didn't answer in time")]
    TimedOut(String),
    /// It answered with an error, or something that isn't its answer.
    #[error("Tailscale's LocalAPI answered {0}")]
    Answered(String),
}
