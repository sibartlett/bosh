//! The db crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

mod catalog_schema;
mod limits_schema;
mod live_schema;
mod playback_schema;
