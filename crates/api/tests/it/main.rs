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
mod profile_named;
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
    let template = std::env::var_os("BOSH_TEST_DB_DIR")
        .filter(|dir| !dir.is_empty())
        .map(|dir| std::path::PathBuf::from(dir).join("api.db"));
    let ready = template.as_ref().is_some_and(|file| file.exists());
    if let Some(file) = template.as_ref().filter(|_| ready) {
        std::fs::copy(file, &path).unwrap();
    }
    // A folder kept between runs can hold an older schema.
    let db = db::Db::open(&path).await.unwrap();
    db.migrate().await.unwrap();
    if !ready
        && let Some(template) = template
        // A folder that can't be written to is a mistake in the setup.
        && let file = tempfile::NamedTempFile::new_in(template.parent().unwrap()).unwrap().into_temp_path()
        && let Err(err) = share(&db, file, &template).await
    {
        // The next test makes its own.
        eprintln!("couldn't share the empty database: {err}");
    }
    db
}

/// Publishes only a complete file, keeping the first if several tests start together.
async fn share(
    db: &db::Db,
    file: tempfile::TempPath,
    template: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    // A snapshot includes changes still in the WAL.
    db.snapshot_to(&file).await?;
    match file.persist_noclobber(template) {
        Err(err) if err.error.kind() != std::io::ErrorKind::AlreadyExists => Err(err.error.into()),
        _ => Ok(()),
    }
}
