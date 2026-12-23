//! The accounts crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

mod app_passwords;
mod configured_provider;
mod household;
mod passkeys;
mod quick_connect;
mod sign_in;
mod soft_passkey;
mod sso;
mod two_step;
