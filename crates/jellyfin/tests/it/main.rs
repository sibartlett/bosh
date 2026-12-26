//! The jellyfin crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

mod apps;
mod cast_receiver;
mod discovery;
mod home_assistant;
mod jellyfin_web;
mod latest;
mod library_covers;
mod list_queries;
mod list_sorts;
mod live_recordings;
mod live_tv;
mod remote;
mod rewatch;
mod shapes;
mod signed_out;
mod swiftfin;
mod transcoder;
mod trusted_proxies;
