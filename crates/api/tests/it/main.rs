//! The api crate's integration tests, in one program so it links once:
//! each module is an area (specs/practices.md#testing).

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

/// Each test writes its own database. Nextest runs tests in separate
/// processes, so share the empty schema through the run's temporary folder.
#[allow(clippy::unwrap_used)]
async fn database(dir: &std::path::Path) -> db::Db {
    let path = dir.join("bosh.db");
    let template = std::env::var_os("BOSH_TEST_DB_DIR").map(|dir| std::path::Path::new(&dir).join("api.db"));
    if let Some(file) = &template
        && file.exists()
    {
        std::fs::copy(file, &path).unwrap();
        return db::Db::open(&path).await.unwrap();
    }

    let db = db::Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    if let Some(template) = template {
        // A snapshot includes changes still in the WAL. Publish only a
        // complete file, keeping the first if several tests start together.
        let file = tempfile::NamedTempFile::new_in(template.parent().unwrap()).unwrap().into_temp_path();
        db.snapshot_to(&file).await.unwrap();
        if let Err(err) = file.persist_noclobber(template) {
            assert_eq!(err.error.kind(), std::io::ErrorKind::AlreadyExists, "{err}");
        }
    }
    db
}
