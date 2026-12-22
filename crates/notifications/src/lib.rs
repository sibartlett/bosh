//! Profile notifications, history, delivery and download reminders.
//!
//! - [`Push`]: the server's VAPID keys, browsers' subscriptions (one per
//!   profile and device, at most [`push::PER_PROFILE`] a profile), and
//!   sending, with subscriptions the push service refuses dropped.
//! - [`nudges`]: when a device is told about its downloads.

pub mod alerts;
pub mod delivery;
pub mod inbox;
pub mod notifier;
pub mod nudges;
pub mod push;
pub mod routes;
mod topic;
pub mod updates;

pub use nudges::{Due, Facts, Say, Told};
pub use push::{Hosts, HttpTransport, Push, PushError, Sent, Subscribed, Subscription, Transport};
