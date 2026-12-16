//! The oidc crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).
//!
//! `fake` stands a provider of the test's own in for a real one: its keys
//! made by ring, its answers what each test needs. `providers` signs in
//! through real ones (Authelia and Authentik) in Docker, where CI starts
//! them; it skips without them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod fake;
mod flow;
mod providers;
