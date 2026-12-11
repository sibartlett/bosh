//! Notifications (notifications.md): for now web push alone, for the
//! download kinds (`download_ready`, and nudges to collect), brought
//! forward from phase 1d. The rest of notifications is still to build.
//!
//! - [`Push`]: the server's VAPID keys, browsers' subscriptions (one per
//!   profile and device, at most [`push::PER_PROFILE`] a profile), and
//!   sending, with subscriptions the push service refuses dropped.
//! - [`nudges`]: when a device is told about its downloads.

pub mod nudges;
pub mod push;
mod topic;

pub use nudges::{Due, Facts, Say, Told};
pub use push::{Hosts, HttpTransport, Push, PushError, Sent, Subscribed, Subscription, Transport};
