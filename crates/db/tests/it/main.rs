//! The db crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

mod catalog_schema;
mod leaving;
mod live_schema;
mod notifications;
mod playback_schema;
