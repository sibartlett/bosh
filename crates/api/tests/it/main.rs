//! The api crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

mod access;
mod activity;
mod activity_now;
mod address;
mod artwork;
mod attention;
mod auth;
mod automation;
mod background;
mod backups;
mod bench;
mod cast;
mod collections;
mod connections;
mod downloads;
mod forget;
mod household;
mod libraries;
mod limits;
mod live;
mod live_recordings;
mod live_watch;
mod log_secrets;
mod logos;
mod logs;
mod moving_in;
mod my_list;
mod not_here;
mod paging;
mod passkeys;
mod people;
mod places;
mod play;
mod proxies_setting;
mod push;
mod queue;
mod related;
mod remote;
mod requests;
mod requests_rows;
mod routes;
mod schedules_direct;
mod search;
// The accounts' tests' passkey authenticator.
mod shows;
mod shows_playing;
#[path = "../../../accounts/tests/it/soft_passkey.rs"]
mod soft_passkey;
mod sso;
mod tailscale;
mod task_runs;
mod told;
mod trusted_proxies;
mod two_step;
mod watched;
mod works;

/// The empty database of a test's own server, in its folder.
async fn database(dir: &std::path::Path) -> db::Db {
    db::migrated(&dir.join("bosh.db")).await
}
