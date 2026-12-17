//! Automation's rules above the roles
//! ([automation.md](../../../specs/automation.md)). So far, Radarr's and
//! Sonarr's webhooks ([`Hooks`]): each connection's key, and the reads of
//! its API they prompt. Wants made by requests, reading their progress and
//! the connections' monitored titles come next, and take the prompts from
//! [`Hooks::take_due`].

mod hooks;

pub use hooks::{HookError, Hooks, KEY_LENGTH};
