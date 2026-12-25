//! The `bosh` program: the server, and its commands
//! ([ops.md](../../../specs/ops.md#the-command-line)).
//!
//! So far `bosh run` takes the data folder, puts a prepared restore in
//! place, takes up a backup copied in by hand, makes its keys, starts the
//! logs, opens the database, prints the setup code while there's no
//! account, then serves the API and the web client and runs the job queue
//! (scanning, matching, probing and backups among its jobs), the
//! connections to what's outside and the managed transcoder until it's
//! stopped, or restarts after a restore; `bosh backup` makes a backup,
//! `bosh restore` restores one, and `bosh health` asks a running server
//! whether it's ready. The server's other parts come next.

mod commands;
mod config;
mod data;
mod database;
mod environment;
mod health;
mod limits_sink;
mod logging;

use std::io;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use config::{Config, ConfigError, Flags};
use context::Context;
use data::{DataError, DataFolder};

/// The commit this was built from, as the build found it (build.rs).
const COMMIT: Option<&str> = option_env!("BOSH_BUILT_FROM");

#[derive(Parser, Debug)]
#[command(name = "bosh", version, about = "The Bosh media server", after_help = environment::HELP)]
struct Cli {
    #[command(flatten)]
    flags: Flags,
    #[command(subcommand)]
    command: Option<Command>,
}

impl Cli {
    /// The command line clap parsed into `matches`, noting which values
    /// came from the environment.
    fn read(matches: clap::ArgMatches) -> Self {
        let mut cli = Self::from_arg_matches(&matches).unwrap_or_else(|err| err.format(&mut Self::command()).exit());
        cli.flags.note_sources(&matches);
        cli
    }
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run the server (what `bosh` alone does)
    Run,
    /// Make a backup, the server running or not
    Backup {
        /// Write it to this folder instead of the backups folder, leaving the
        /// backups there alone
        #[arg(long)]
        to: Option<std::path::PathBuf>,
    },
    /// Restore a backup, replacing everything, with the server stopped
    Restore {
        /// The backup file
        file: std::path::PathBuf,
        /// Restore without the keys the backup holds: this server keeps
        /// its own, or makes new ones
        #[arg(long)]
        without_keys: bool,
        /// Read the backup's passphrase from this file, rather than asking
        #[arg(long, conflicts_with = "without_keys")]
        passphrase_file: Option<std::path::PathBuf>,
        /// Don't back up the present database first (when it's damaged,
        /// say)
        #[arg(long)]
        no_backup_first: bool,
    },
    /// Check that the server on this computer takes requests: exits 0 if it does
    Health,
    /// Set a new password for an account, with the server stopped: it ends
    /// the account's sessions, and leaves two-step sign-in as it is
    ResetPassword {
        /// The account's sign-in name
        name: String,
        /// Read the new password from this file, rather than asking
        #[arg(long)]
        password_file: Option<std::path::PathBuf>,
    },
    /// Turn off an account's two-step sign-in, its passkeys with it, with
    /// the server stopped: for someone with no app, passkey or recovery
    /// code left. It ends the account's sessions
    ResetTwoStep {
        /// The account's sign-in name
        name: String,
    },
}

#[derive(Debug, thiserror::Error)]
enum RunError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Environment(#[from] environment::EnvironmentError),
    #[error(transparent)]
    Data(#[from] DataError),
    #[error(transparent)]
    Levels(#[from] logging::LevelsError),
    #[error(transparent)]
    Database(#[from] database::OpenError),
    #[error("notifications can't be told which mail server to use: {0}")]
    MailServer(#[source] db::DbError),
    #[error("the sign-in provider in use can't be told: {0}")]
    SignOn(#[source] accounts::AccountsError),
    #[error("can't start the async runtime: {0}")]
    Runtime(#[source] io::Error),
    #[error("can't listen on {0}: {1}{hint}", hint = listen_hint(.1))]
    Listen(SocketAddr, #[source] io::Error),
    #[error("the server stopped serving: {0}")]
    Serve(#[source] io::Error),
    #[error(transparent)]
    Health(#[from] health::HealthError),
    #[error("can't make a client for requests outside the server: {0}")]
    Pictures(#[from] integrations::OutsideError),
    #[error("the restore prepared couldn't be put in place: {0} (it's tried again at the next start)")]
    Restore(#[source] io::Error),
    #[error("bosh.db is a backup copied into place, and it can't be taken up: {0}")]
    Adopt(#[source] backups::restore::RestoreError),
    #[error(transparent)]
    Backup(#[from] backups::BackupError),
    #[error(transparent)]
    Restoring(#[from] backups::restore::RestoreError),
    #[error("{0}")]
    Command(String),
}

fn listen_hint(err: &io::Error) -> &'static str {
    match err.kind() {
        io::ErrorKind::AddrInUse => " (another program has it: give another port with --listen or BOSH_LISTEN)",
        io::ErrorKind::AddrNotAvailable => " (this computer has no such address)",
        io::ErrorKind::PermissionDenied => " (ports below 1024 need special rights: use a higher one)",
        _ => "",
    }
}

/// How long requests still running at a stop may take to finish; what's
/// still running after it ends with the process (the runtime drops it).
const STOP_WAIT: Duration = Duration::from_secs(10);
/// How long the job queue may take to stop: its jobs' wait, and a little
/// more to record how they ended.
const JOBS_STOP_WAIT: Duration = jobs::STOP_WAIT.saturating_add(Duration::from_secs(5));
/// How long the managed transcoder may take to stop.
const TRANSCODER_STOP_WAIT: Duration = Duration::from_secs(10);
/// How long the database may take to close at a stop.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// How long a restart waits for the database to close, before it stops
/// the process instead.
const RESTART_CLOSE_WAIT: Duration = Duration::from_secs(60);

fn main() -> ExitCode {
    let cli = Cli::read(Cli::command().get_matches());
    let result = match cli.command.unwrap_or(Command::Run) {
        Command::Run => run(&cli.flags),
        Command::Backup { to } => commands::backup(&cli.flags, to.as_deref()),
        Command::Restore { file, without_keys, passphrase_file, no_backup_first } => {
            commands::restore(&cli.flags, &file, without_keys, passphrase_file.as_deref(), !no_backup_first)
        }
        Command::Health => health(&cli.flags),
        Command::ResetPassword { name, password_file } => {
            commands::reset_password(&cli.flags, &name, password_file.as_deref())
        }
        Command::ResetTwoStep { name } => commands::reset_two_step(&cli.flags, &name),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            // Once logging has started, it writes to standard error too.
            if tracing::dispatcher::has_been_set() {
                tracing::error!("{err}");
            } else {
                eprintln!("bosh: {err}");
            }
            ExitCode::FAILURE
        }
    }
}

/// `bosh health`: asks the server at the configured address, writing
/// nothing to the data folder. The address comes from the environment and
/// `bosh.toml`, as the server's does, so a `--listen` given only to
/// `bosh run` isn't seen.
fn health(flags: &Flags) -> Result<(), RunError> {
    let config = Config::resolve(flags)?;
    Ok(health::check(health::address(config.listen))?)
}

/// How a run of the server ended.
enum Ended {
    Stopped,
    /// A restore is ready, or a backup's keys were dealt with: it starts
    /// again, in the same process, holding the same lock.
    Restart,
}

fn run(flags: &Flags) -> Result<(), RunError> {
    let config = Config::resolve(flags)?;
    config.refuse_wide_proxies()?;
    let configured = environment::settings(&|name| std::env::var_os(name))?;
    let filter = logging::filter(&config.log)?;
    // Locked before anything is written, so a second copy leaves the first's
    // files, its log included, alone.
    let folder = DataFolder::lock(&config.data_dir)?;
    let context = Context::system();
    let clock: Arc<dyn context::Clock> = Arc::new(context::SystemClock::new());
    let apply = logging::init(filter, config.log_format, &logging::log_file(folder.path()), clock.clone());
    // The managed transcoder reads `BOSH_LOG` as it starts.
    let transcoder_levels = logs::levels::transcoder_levels(std::env::var("BOSH_LOG").ok().as_deref());
    let levels = logs::Levels::new(&config.log, &transcoder_levels, apply);
    loop {
        match run_once(&config, &configured, &folder, &context, &levels, &clock)? {
            Ended::Stopped => return Ok(()),
            Ended::Restart => {
                // A restart goes back to the config's levels, as a new process would.
                levels.clear();
                tracing::info!("Bosh restarting");
            }
        }
    }
}

fn run_once(
    config: &Config,
    configured: &environment::Settings,
    folder: &DataFolder,
    context: &Context,
    levels: &logs::Levels,
    clock: &Arc<dyn context::Clock>,
) -> Result<Ended, RunError> {
    // Before the keys are read and the database opens: a restore prepared
    // replaces both.
    backups::restore::finish_pending(folder.path()).map_err(RunError::Restore)?;
    backups::restore::clear_uploads(folder.path());
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(RunError::Runtime)?;
    // Boxed: the whole server's future is large, and `block_on` would keep
    // it on the main thread's stack, which on Windows is 1 MiB, against
    // 8 on Linux and macOS. It overflowed there once.
    let result = runtime.block_on(Box::pin(async {
        // Listened for before anything slow, so a stop from then on is never
        // the system's default (ending the process at once).
        let stop = stop_signal();
        tokio::pin!(stop);
        // A backup copied into place by hand is taken up before the keys
        // are read: its keys may be what's missing.
        match backups::restore::adopt(folder.path()).await.map_err(RunError::Adopt)? {
            backups::restore::Adopted::NeedsKeys(checked) => {
                return wait_for_keys(config, folder.path(), context, *checked, &mut stop).await;
            }
            backups::restore::Adopted::Done => {
                tracing::info!("Took up the backup copied into place: everyone signs in again")
            }
            backups::restore::Adopted::No => {}
        }
        let keys = folder.keys(context.random())?;
        let secret_key = integrations::SecretKey::derive(keys.secret.bytes());
        // Signing in through an OpenID Connect provider: its client, made
        // before the database is open too.
        let oidc = Arc::new(oidc::Oidc::new(context.clone())?);
        // Made before the database is open, so failing leaves nothing to close.
        let picture_client = metadata::picture_client(context.clone())?;
        // DB-IP's country list, for places beside addresses: the public
        // internet only, with a budget of its own.
        let places_client = integrations::OutsideClient::new(
            context.clone(),
            integrations::Reach::Public,
            integrations::Budget::new(context.clone(), integrations::Limits::default()),
            integrations::Redactor::default(),
        )?;
        // A migration or the backup before it can take a while on a large
        // library; a stop meanwhile ends it there (each migration is a
        // transaction, and the backup a partial file until it's whole).
        let db = tokio::select! {
            db = database::open(folder.path(), context, keys.pair(), configured.backup_folder.clone()) => db?,
            () = &mut stop => {
                tracing::info!("Bosh stopped before it started");
                return Ok(Ended::Stopped);
            }
        };
        let listener = match tokio::net::TcpListener::bind(config.listen).await {
            Ok(listener) => listener,
            Err(err) => {
                db.close().await;
                return Err(RunError::Listen(config.listen, err));
            }
        };
        let listen = listener.local_addr().unwrap_or(config.listen);
        let context = context.clone();
        let accounts = accounts::Accounts::new(context.clone(), db.clone())
            .with_secret_key(keys.secret.bytes())
            .with_sign_in_kind(oidc);
        // Before anyone signs in.
        if let Err(err) = accounts.use_configured_provider(configured.sign_on.clone()).await {
            db.close().await;
            return Err(RunError::SignOn(err));
        }
        // The server's time zone, before anything reads a date in it.
        if let Err(why) = database::use_server_zone(&context, &db).await {
            why.log();
        }
        tracing::info!(zone = context.zone().name(), "the server's time zone");
        let auth = Arc::new(api::SessionAuth::new(accounts.clone()));
        let catalog = catalog::Catalog::new(context.clone(), db.clone());
        let people_changes = catalog.people_changes();
        let rows_changes = catalog.rows_changes();
        // Integrations register here as they're built.
        let mut registry = integrations::Registry::new();
        for integration in built_integrations(&context) {
            if let Err(err) = registry.register(integration) {
                tracing::error!("an integration couldn't register: {err}");
            }
        }
        let connections = integrations::Connections::with_configured(
            context.clone(),
            db.clone(),
            registry,
            secret_key,
            folder.path().join("cache").join("connections"),
            configured.connections.clone(),
        );
        let mail_server = connections.store().configured(smtp::ID).map(|info| info.id);
        if let Err(err) = notifications::routes::mail_server(&db, mail_server).await {
            db.close().await;
            return Err(RunError::MailServer(err));
        }
        match connections.store().list().await {
            Ok(listed) => {
                let ids: Vec<_> = listed.iter().map(|info| info.id).collect();
                if let Err(err) = notifications::alerts::only_connections(&db, &ids).await {
                    tracing::warn!("alerts about connections not used now can't be closed: {err}");
                }
            }
            Err(err) => tracing::warn!("the connections can't be read, to close alerts about others: {err}"),
        }
        // The parts register their jobs' handlers and schedules here as
        // they're built.
        let (health_check, health_schedule) = connections.health_check();
        // The one pool for work that holds a processor: the queue's, and
        // resizing pictures.
        let cpu = jobs::CpuPool::for_this_computer();
        // Pictures are fetched into `blobs/`, and served from there, made
        // the size apps ask for and kept a while in `cache/pictures/`.
        let resizer =
            metadata::Resizer::new(context.clone(), folder.path().join("cache").join("pictures"), cpu.clone());
        let blobs =
            metadata::Blobs::new(folder.path().join("blobs")).with_resizer(resizer).with_context(context.clone());
        // A scan that finds new or changed files has them probed and its
        // library's works matched; pictures beside them go to `blobs/` too,
        // and a provider's chosen when one goes is fetched.
        let scanner = scan::Scanner::with_follow_ups(
            context.clone(),
            catalog.clone(),
            connections.clone(),
            vec![
                scan::FollowUp::Location(playback::probe::PROBE),
                scan::FollowUp::Library(metadata::MATCH),
                scan::FollowUp::Server(metadata::FETCH),
                // A first scan fills the tables most: they're measured again.
                scan::FollowUp::AfterFirst(jobs::statistics::STATISTICS),
            ],
            Some(blobs.clone()),
        );
        // Each scan's start and end goes on the event stream.
        let scan_changes = scanner.changes();
        // Locations are watched where they can be, and walked on a schedule
        // (scanning.md#finding-changes).
        let watcher = scan::watch::Watcher::new(context.clone(), catalog.clone(), connections.clone());
        // Matching finds its own work on its schedule, the first run a
        // minute after start.
        let matcher = metadata::Matcher::new(context.clone(), catalog.clone(), connections.clone());
        // TMDB's lists keep their posters, fetched as other pictures are.
        let list_pictures = picture_client.clone();
        let fetcher = metadata::Fetcher::new(catalog.clone(), blobs.clone(), picture_client);
        // A library's matched works, fetched again when its language or
        // country changes.
        let refresher = metadata::Refresher::new(catalog.clone(), connections.clone());
        let works_changes = (matcher.changes(), fetcher.changes(), refresher.changes());
        let works_catalog = catalog.clone();
        // What can change works' ratings, and so who may see them, outside
        // the API: sessions playing what that keeps out end
        // (accounts.md#limits).
        let ratings_changes = (matcher.changes(), refresher.changes(), scanner.changes(), scanner.nfos_written());
        let transcoders = playback::Transcoders::new();
        let prober = playback::Prober::new(catalog.clone(), connections.clone(), transcoders.clone());
        let playback = playback::Playback::new(
            context.clone(),
            db.clone(),
            catalog.clone(),
            connections.clone(),
            transcoders.clone(),
        );
        // Before anything plays; without them, the defaults hold.
        if let Err(err) = playback.load_settings().await {
            tracing::error!("the playback settings can't be read, so the defaults hold: {err}");
        }
        // Plays a stop left open end where they were last written: nothing
        // plays yet (web.md#activity).
        if let Err(err) = playback.close_open_plays().await {
            tracing::error!("History's plays left open can't be closed: {err}");
        }
        // Seek previews, made in the background (scanning.md#background-work)
        // and kept in `generated/` (ops.md#the-data-folder).
        let previews = playback::Previews::new(
            context.clone(),
            db.clone(),
            catalog.clone(),
            connections.clone(),
            transcoders.clone(),
            folder.path().join("generated"),
        );
        playback.set_previews(previews.clone());
        // Converted downloads (playback.md#converted-downloads), made by the
        // transcoder and kept in `conversions/` (ops.md#the-data-folder).
        let downloads = playback::Downloads::new(playback.clone(), folder.path().join("conversions"));
        // Scans and probes of a location hold its storage as its seek
        // previews do: a hard disk is read for one of them at once.
        let storage: jobs::StorageClaims = {
            let previews = previews.clone();
            Arc::new(move |location| previews.read_claims(location))
        };
        scanner.set_storage(storage.clone());
        prober.set_storage(storage);
        // The server's numbers for Activity, read every 10 seconds
        // (ops.md#metrics).
        let machine = playback::Machine::new(playback.clone(), folder.path().to_path_buf());
        // Works' ages from their ratings, for age limits: worked out again
        // at each start, so they follow a changed table (ratings/).
        if let Err(err) = catalog.rate_all().await {
            tracing::error!("works' ages can't be read from their ratings: {err}");
        }
        // Watched dates ahead of the clock, from before it was put back:
        // they'd hold new plays out of Continue Watching until it caught up.
        match catalog.date_no_mark_ahead().await {
            Ok(0) => {}
            Ok(marks) => tracing::info!(marks, "watched dates ahead of the clock were put back as now"),
            Err(err) => tracing::error!("watched dates ahead of the clock can't be put back: {err}"),
        }
        // What each profile may see and play (accounts.md#limits): the
        // Jellyfin-compatible API and casting ask it as the server's API
        // does.
        let seer =
            limits::Seer::new(limits::ProfileLimits::new(context.clone(), db.clone()), Arc::new(accounts.clone()));
        // New profiles and invitations' accounts get their limits, and a
        // switch asks whether the profile sees more, through it.
        let accounts = accounts.with_limits(Arc::new(limits_sink::LimitsSink(seer.clone())));
        let backups = backups::Backups::new(
            context.clone(),
            db.clone(),
            folder.path(),
            configured.backup_folder.clone(),
            Some(keys.pair()),
            database::uploads(catalog.clone()),
        );
        // On its own: a share that's gone may take long to say so.
        tokio::spawn({
            let backups = backups.clone();
            async move {
                if let Some(err) = backups.folder_problem().await {
                    tracing::warn!("backups can't be made where BOSH_BACKUP_DIR says: {err}");
                }
            }
        });
        // Live TV (live.md): providers' lineups and guides refreshed as
        // Live jobs, tuners found on the network, logos kept in `blobs/`.
        let live =
            live::Live::with(context.clone(), db.clone(), connections.clone(), Some(blobs.clone()), tuner_discovery());
        // Watching channels (live.md#tuning): each tuner's pause buffer in
        // `cache/live/`, HLS through the transcoder for devices that play
        // no raw stream.
        let tuning = live::tuning::Tuning::new(
            live.clone(),
            folder.path().join("cache").join("live"),
            Some(transcoders.clone()),
            live::tuning::Timings::default(),
        );
        let [live_due, live_refresh, live_guide] = live.handlers();
        let [daily_backup, backup_now] = backups::jobs::handlers(&backups);
        // Moving in from Plex (moving-in.md): one Upkeep job per move,
        // which waits for a Plex sign-in after a restart (the token is
        // kept in memory only).
        let moving_in = moving_in::MovingIn::new(
            context.clone(),
            db.clone(),
            catalog.clone(),
            accounts.clone(),
            seer.limits().clone(),
            backups.clone(),
            connections.clone(),
            moving_in::PlexUrls::default(),
        );
        // Pictures chosen on Plex are kept in `blobs/`.
        moving_in.set_blobs(blobs.clone());
        // Places beside addresses (ops.md#places-for-addresses): off until an
        // administrator turns them on, then DB-IP's country list in
        // `places/`, downloaded with its own budget, or a file the config
        // file or Settings → Network names.
        let places = places::Places::new(
            context.clone(),
            db.clone(),
            places_client,
            places::Options {
                config_file: config.places_file.clone(),
                ..places::Options::new(folder.path().join("places"))
            },
        );
        if let Err(err) = places.load().await {
            tracing::error!("the settings for places can't be read, so places are off for now: {err}");
        }
        // Home or away is told by the server's own networks, as places read
        // them, for playing and what's sent as for Activity's places.
        playback.set_places(places.clone());
        machine.traffic().set_places(places.clone());
        // The order per-file background work goes in (scanning.md#the-order).
        let [rank_changed, rank_all] = catalog::Ranks::schedules();
        let [watch_changed, watch_all] = catalog::WatchStates::schedules();
        let jobs = jobs::Jobs::builder(context.clone(), db.clone())
            .cpu(cpu)
            .handler(moving_in.handler())
            .handler(daily_backup)
            .handler(backup_now)
            .schedule(backups::jobs::schedule())
            .handler(places::jobs::handler(&places))
            .schedule(places::jobs::schedule())
            .handler(health_check)
            .schedule(health_schedule)
            .handler(scanner.clone())
            .handler(watcher.clone())
            .schedule(scan::watch::walks_schedule())
            .handler(matcher)
            .schedule(metadata::Matcher::schedule())
            .handler(refresher)
            // TMDB's lists for Requests' rows (catalog.md#requests-rows).
            .handler(metadata::tmdb_lists::handler(catalog.clone(), connections.clone(), blobs.clone(), list_pictures))
            .schedule(metadata::tmdb_lists::schedule())
            .handler(fetcher.clone())
            .schedule(metadata::Fetcher::schedule())
            // Pictures nothing uses any more leave `blobs/` (ops.md#clean-up).
            .handler(metadata::ClearUp::new(catalog.clone(), blobs.clone()))
            .schedule(metadata::ClearUp::schedule())
            .handler(prober)
            .schedule(playback::Prober::schedule())
            .handler(playback.prune_handler())
            .schedule(playback::Playback::prune_schedule())
            // The database's statistics, so SQLite plans queries well
            // (ops.md#the-databases-statistics).
            .handler(jobs::statistics::handler())
            .schedule(jobs::statistics::schedule())
            .handler(live_due)
            .handler(live_refresh)
            .handler(live_guide)
            .schedule(live::Live::schedule())
            .handler(catalog::Ranks::new(catalog.clone(), Arc::new(limits_sink::RankAccess(seer.clone()))))
            .schedule(rank_changed)
            .schedule(rank_all)
            // Each profile's shows' watch states, kept for browsing by what's
            // watched (catalog.md#a-shows-watch-state).
            .handler(catalog::WatchStates::new(catalog.clone(), Arc::new(limits_sink::RankAccess(seer.clone()))))
            .schedule(watch_changed)
            .schedule(watch_all)
            .handler(previews.clone())
            .schedule(playback::Previews::schedule())
            .capacity(playback::previews::TRANSCODER_SLOT, playback::previews::TRANSCODER_SLOTS)
            .handler(downloads.handler())
            .capacity(playback::downloads::TRANSCODER_SLOT, playback::downloads::AT_ONCE)
            // Clearing up converted downloads: files nobody collected,
            // ended downloads (ops.md#clean-up).
            .handler(downloads.clear_up_handler())
            .schedule(playback::Downloads::clear_up_schedule())
            .build();
        previews.set_jobs(jobs.clone());
        downloads.set_jobs(jobs.clone());
        if let Err(err) = downloads.resume().await {
            tracing::error!("converted downloads waiting their turn can't be queued: {err}");
        }
        // A picture found gone from `blobs/` as it's served, by the API or
        // the Jellyfin-compatible API, is fetched again.
        blobs.on_missing(scan::artwork::BlobRepair::new(catalog.clone(), jobs.clone()), context.clone());
        // Which disks the libraries' folders are on, for previews' turns;
        // off the start, as a share may be slow to answer.
        tokio::spawn(previews.clone().find_storages_once_up());
        moving_in.set_jobs(jobs.clone());
        if let Err(err) = moving_in.recover().await {
            tracing::error!("a move left running with no job can't be stopped yet: {err}");
        }
        places.set_jobs(jobs.clone());
        if let Err(err) = previews.forget_now(&jobs).await {
            tracing::error!("seek previews asked for now can't be put back to quiet hours: {err}");
        }
        // Recording programs (live.md#recordings): rules, the schedule,
        // and recordings written to `recordings/` unless set elsewhere.
        let recordings = live::recordings::Recordings::new(
            tuning.clone(),
            catalog.clone(),
            Some(seer.clone()),
            Some(jobs.clone()),
            folder.path().join("recordings"),
            live::recordings::RecordTimings::default(),
        );
        // Plex's DVR rules are brought into these.
        moving_in.set_recordings(recordings.clone());
        let (jellyfin_catalog, jellyfin_blobs, jellyfin_seer) = (catalog.clone(), blobs.clone(), seer.clone());
        // A restore, once it's ready, asks for this.
        let (restart, mut restarting) = tokio::sync::watch::channel(false);
        // Casting to the network's devices (casting.md): off until an
        // administrator turns it on. Devices fetch streams from the address
        // the server listens on.
        let casting = cast::Casting::new(
            context.clone(),
            db.clone(),
            catalog.clone(),
            playback.clone(),
            keys.secret.bytes(),
            cast::Options {
                seer: Some(seer),
                ..cast::Options::new(cast::Listening { address: listen, loopback: false })
            },
        );
        // An account marked home, or no longer, reaches the devices or not
        // at once (casting.md#who-may-cast): followed from before they're
        // loaded, so no change is missed between.
        let home_changes = accounts.home_changes();
        if let Err(err) = casting.load().await {
            tracing::error!("casting's settings can't be read, so casting is off for now: {err}");
        }
        casting.follow_home(home_changes);
        // Channels cast as viewers of Live TV's (casting.md#live-tv).
        casting.serve_live(tuning.clone());
        // The reverse proxies whose forwarded headers are believed
        // (remote.md#named-proxies): the configuration's, else the list
        // Settings → Network keeps, read as each request comes.
        let trusted_proxies = match config.trusted_proxies.clone() {
            Some((trusted, set_by)) => proxies::Proxies::configured(context.clone(), trusted, set_by),
            None => proxies::Proxies::kept(context.clone(), db.clone()).await.unwrap_or_else(|err| {
                tracing::error!("the trusted proxies can't be read, so none are trusted for now: {err}");
                proxies::Proxies::default()
            }),
        };
        // Whichever they are, where pages on HTTPS came from before this
        // start (accounts.md#password-sign-in).
        if let Err(err) = trusted_proxies.remember_https(db.clone()).await {
            tracing::error!(
                "the addresses pages on HTTPS come from can't be read, so while password sign-in is off the owner's \
                 password isn't accepted at home until they can: {err}"
            );
        }
        // Bosh's address and its checks (remote.md#one-address), the checks'
        // answers signed with the server's own key. Without it, Settings →
        // Network → Address answers `unavailable`.
        let configured_address = configured.address.clone();
        let opened = match away::Signer::from_seed(keys.identity.bytes()) {
            Some(signer) => away::Away::with_configured(db.clone(), context.clone(), signer, configured_address)
                .await
                .map_err(|err| {
                    tracing::error!("Bosh's address can't be read, so it's left out for now: {err}");
                }),
            None => {
                tracing::error!("identity.key isn't a key, so Bosh's address is left out for now");
                Err(())
            }
        };
        if let Ok((away, before)) = &opened {
            let now = away.address();
            if let Some(before) = before {
                let set_by = if away.configured() { "the environment sets" } else { "Settings has" };
                tracing::info!(target: "settings", %before, "Bosh's address changed: {now}, as {set_by} it");
            }
            // At every start, so one that fails is made up for by the next
            // (remote.md#from-the-environment).
            accounts.boshs_address(now.url().as_deref(), accounts::passkeys::Follow::Started).await;
        }
        let away = opened.map(|(away, _)| away);
        // Requests and wants, sent through Radarr and Sonarr and read back
        // (automation.md#wants); webhooks only hurry the reads.
        let hooks = automation::Hooks::new(context.clone(), db.clone());
        let automation = automation::Automation::new(
            context.clone(),
            db.clone(),
            catalog.clone(),
            connections.clone(),
            Some(jobs.clone()),
            hooks.clone(),
            automation::Timings::default(),
        );
        let api = api::Api::new(
            context.clone(),
            db.clone(),
            accounts.clone(),
            catalog,
            connections.clone(),
            jobs.clone(),
            auth,
        )
        .with_commit(COMMIT)
        .with_blobs(blobs)
        .with_fetcher(fetcher)
        .with_playback(playback.clone())
        .with_logs(folder.path().to_path_buf(), levels.clone())
        .with_machine(machine.clone())
        .with_casting(casting)
        .with_places(places.clone())
        .with_scans(scanner, watcher.clone())
        .with_backups(backups.clone(), restart.clone())
        .with_moving_in(moving_in.clone())
        .with_live(live)
        .with_tuning(tuning.clone())
        .with_recordings(recordings.clone())
        .with_previews(previews.clone())
        .with_proxies(trusted_proxies)
        .with_away(away.ok())
        // Signing in on the tailnet asks the local tailscaled who a browser
        // is, once the owner turns it on (accounts.md#tailscale).
        .with_tailscale(tailscale::LocalApi::new(config.tailscale_socket.clone()))
        .with_downloads(downloads.clone())
        // Radarr's and Sonarr's webhooks mark their connections due a read
        // (automation.md#security).
        .with_hooks(hooks)
        .with_listening(listen)
        .with_automation(automation.clone());
        // Web push for profile notifications and download reminders
        // (notifications.md#downloads-by-web-push): its keys sealed with
        // `secret.key`'s secrets, sent over the public internet to the
        // browsers' push services alone.
        let api = match notifications::HttpTransport::new(context.clone()) {
            Ok(transport) => api.with_push(notifications::Push::new(
                context.clone(),
                db.clone(),
                keys.secret.bytes(),
                Arc::new(transport),
                notifications::Hosts::known(),
            )),
            Err(err) => {
                tracing::error!("web push can't be set up, so notifications stay in Bosh: {err}");
                api
            }
        };
        // The Jellyfin-compatible API answers its apps' requests in front
        // of the server's own (jellyfin.md). Both write words in the
        // server's language, the API's one cache of it, read again when
        // Settings → Server changes it.
        let jellyfin = jellyfin::Jellyfin::new(
            context.clone(),
            accounts.clone(),
            jellyfin_catalog,
            playback.clone(),
            Some(jellyfin_blobs),
            jellyfin_seer,
            keys.secret.bytes(),
            api.server_language(),
        )
        // Jellyfin apps list and control the server's targets, and join
        // them (jellyfin.md#sessions-and-remote-control).
        .with_targets(api.targets().clone())
        // and watch Live TV (jellyfin.md#live-tv), and record it.
        .with_live(tuning.clone())
        .with_recordings(recordings.clone())
        // and their devices are among the account's, which a profile's
        // downloads may be limited to (jellyfin.md#downloads).
        .with_downloads(downloads);
        // Jellyfin apps on the local network find the server by themselves
        // (jellyfin.md#discovery), unless Settings → Other apps turns it
        // off; a port another program has is said, never a failure.
        let discovery = jellyfin.discovery(jellyfin::discovery::Options {
            port: config.discovery_port,
            ipv6_only: jellyfin::discovery::ipv6_only(&listener),
            ..jellyfin::discovery::Options::new(listen)
        });
        let api = api
            .with_front(Arc::new({
                let jellyfin = jellyfin.clone();
                move |router| jellyfin.in_front_of(router)
            }))
            .with_discovery(Arc::new({
                let listening = discovery.listening();
                move || discovery_state(*listening.borrow())
            }));
        // Sessions' progress is written every 10 seconds, and all of it at
        // the stop, before the transcoder and the database go.
        let (stop_playback, playback_stopping) = tokio::sync::watch::channel(false);
        let mut measuring = tokio::spawn(machine.run(playback::SystemMeasure::new(), playback_stopping.clone()));
        let mut tuned = tokio::spawn(tuning.clone().run(playback_stopping.clone()));
        // A supplied country list is read again when it changes, and the
        // server's networks each minute.
        tokio::spawn(places.clone().watch(playback_stopping.clone()));
        let mut recorded = tokio::spawn(recordings.clone().run(playback_stopping.clone()));
        tokio::spawn(automation.run(playback_stopping.clone()));
        // Background work waits for quiet hours, and while anyone watches
        // (scanning.md#background-work).
        // Told once before the queue first runs, so what's queued doesn't
        // start in the day.
        previews.tell_quiet_hours(&jobs, &context).await;
        tokio::spawn(previews.clone().follow_quiet_hours(jobs.clone(), context.clone(), playback_stopping.clone()));
        tokio::spawn(previews.clone().follow_transcoders(jobs.clone()));
        tokio::spawn(keep_transcoder_levels(levels.clone(), transcoders.clone()));
        // An area logging more ends after its hour.
        tokio::spawn(levels.clone().keep(clock.clone()));
        tokio::spawn(tell_jobs_when_playing(jobs.clone(), playback.clone(), tuning.clone()));
        let mut playing = tokio::spawn(playback.clone().run(playback_stopping));
        let mut serving = tokio::spawn(api.serve(listener));
        let (stop_watching, watching_stopping) = tokio::sync::watch::channel(false);
        let mut watching = tokio::spawn(watcher.run(jobs.clone(), watching_stopping));
        tokio::spawn(send_health_changes(connections.health().changes(), api.hub().clone()));
        // Before the saved connections open: one opening late wakes the
        // refreshes waiting for a provider.
        tokio::spawn(metadata::refresh::hurry_when_a_provider_opens(
            connections.health().changes(),
            connections.clone(),
            jobs.clone(),
        ));
        tokio::spawn(send_scan_changes(scan_changes, api.hub().clone(), jellyfin.clone()));
        tokio::spawn(api.send_scans_queued());
        tokio::spawn(send_people_changes(people_changes, api.hub().clone()));
        tokio::spawn(send_rows_changes(rows_changes, api.hub().clone()));
        let (probed, probed_changes) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(find_probed(
            jobs.changes(playback::probe::PROBE),
            // Unread, every probe there is counts as new: told once.
            works_catalog.changes_seen().await.unwrap_or_default(),
            {
                let catalog = works_catalog.clone();
                move |seen| {
                    let catalog = catalog.clone();
                    async move { catalog.libraries_probed_since(seen).await }
                }
            },
            probed,
        ));
        tokio::spawn(send_works_changes(works_changes, probed_changes, api.hub().clone(), jellyfin.clone()));
        tokio::spawn(send_moved_works(
            moving_in.works_written(),
            move |works| {
                let catalog = works_catalog.clone();
                async move { catalog.libraries_holding(&works).await }
            },
            {
                let (hub, jellyfin) = (api.hub().clone(), jellyfin.clone());
                move |holding: catalog::Holding| {
                    for library in &holding.libraries {
                        jellyfin.library_may_have_changed(*library);
                    }
                    if let Some(event) = api::Event::works_changed(&holding.libraries, holding.elsewhere) {
                        hub.publish(event);
                    }
                }
            },
        ));
        tokio::spawn(tell_jellyfin_library_changes(api.hub().library_changes(), jellyfin.clone()));
        tokio::spawn(end_what_ratings_keep_out(ratings_changes, moving_in.ratings_written(), api.clone()));
        tokio::spawn(api::backups::send_changes(backups.changes(), api.hub().clone()));
        tokio::spawn(api::moving_in::send_changes(moving_in.changes(), api.hub().clone()));
        // Activity's live sessions, and stops told to the Jellyfin apps
        // playing them (web.md#activity).
        tokio::spawn(api.send_activity(playback.changes()));
        tokio::spawn(api.send_activity(tuning.changes()));
        tokio::spawn(api.send_live_endings(tuning.endings()));
        tokio::spawn(api.send_cast_stops());
        // What plays ends with its sign-in (accounts.md#what-ends-with-a-sign-in).
        tokio::spawn(api.clone().end_with_sign_ins());
        tokio::spawn(api.clone().send_previews_ready());
        tokio::spawn(api.clone().send_download_changes());
        tokio::spawn(api.clone().send_nudges());
        tokio::spawn(api.send_recording_changes(recordings.changes()));
        tokio::spawn(jellyfin.clone().tell_stops(playback.changes()));
        tokio::spawn(jellyfin.clone().tell_live_endings(tuning.endings()));
        let mut working = tokio::spawn({
            let jobs = jobs.clone();
            async move {
                if let Err(err) = jobs.run().await {
                    tracing::error!("the job queue stopped: {err}");
                }
            }
        });
        tracing::info!(version = env!("CARGO_PKG_VERSION"), data = %folder.path().display(), %listen, "Bosh started");
        match accounts.setup_code().await {
            Ok(Some(code)) => tracing::warn!(
                "Bosh has no account yet: open {} to make the first one (from another computer, use this one's \
                 name or address for localhost; the setup code is {code}, and a restart makes a new one)",
                setup_link(listen, &code)
            ),
            Ok(None) => {}
            Err(err) => tracing::error!("can't tell whether Bosh has an account: {err}"),
        }
        // Started alongside, not before (ops.md#starting-and-stopping):
        // probes find it once it's up.
        let (stop_transcoder, transcoder_stopping) = tokio::sync::watch::channel(false);
        let mut transcoding = tokio::spawn(managed_transcoder(config, folder.path(), clock.clone()).run(
            context.clone(),
            transcoders,
            transcoder_stopping,
        ));
        // Opened after start, so a slow service never holds it up.
        let opening = tokio::spawn({
            let connections = connections.clone();
            async move {
                // A key the build carries works without setting it up.
                if let Err(err) = connections.add_built_in().await {
                    tracing::error!("the connections for the build's own keys can't be saved: {err}");
                }
                if let Err(err) = connections.open_all().await {
                    tracing::error!("can't read the saved connections: {err}");
                }
                // Saved the first time, so this computer's folders can be
                // a library's.
                if let Err(err) = sources_local::this_computer(&connections).await {
                    tracing::error!("this computer's connection can't be opened: {err}");
                }
            }
        });

        let checking = tokio::spawn(check_sign_on(accounts.clone()));

        let mut restart_after = false;
        let ended = tokio::select! {
            () = &mut stop => None,
            _ = restarting.wait_for(|&restart| restart) => {
                restart_after = true;
                None
            }
            ended = &mut serving => Some(ended),
        };
        if let Some(ended) = ended {
            // Serving ends only after a stop; anything else is a failure.
            jellyfin.stop();
            discovery.stopped(STOP_WAIT).await;
            jobs.stop();
            if tokio::time::timeout(JOBS_STOP_WAIT, &mut working).await.is_err() {
                tracing::warn!("the job queue didn't stop within {} s", JOBS_STOP_WAIT.as_secs());
            }
            opening.abort();
            checking.abort();
            stop_watching_locations(&stop_watching, &mut watching).await;
            stop_playback_sessions(&stop_playback, &mut playing).await;
            stop_recordings(&mut recorded).await;
            // Its tuners stop with the sessions, their connections let go.
            if tokio::time::timeout(STOP_WAIT, &mut tuned).await.is_err() {
                tracing::warn!("Live TV's tuners didn't stop within {} s", STOP_WAIT.as_secs());
            }
            stop_measuring(&mut measuring).await;
            stop_managed_transcoder(&stop_transcoder, &mut transcoding).await;
            close_connections(&connections).await;
            db.close().await;
            let err = match ended {
                Ok(Ok(())) => io::Error::other("it ended by itself"),
                Ok(Err(err)) => err,
                Err(err) => io::Error::other(err),
            };
            return Err(RunError::Serve(err));
        }

        tracing::info!(restart = restart_after, "Bosh stopping");
        // No more scans are queued for changes.
        let _ = stop_watching.send(true);
        api.stop();
        jellyfin.stop();
        jobs.stop();
        let (served, worked) = tokio::join!(
            tokio::time::timeout(STOP_WAIT, &mut serving),
            tokio::time::timeout(JOBS_STOP_WAIT, &mut working)
        );
        discovery.stopped(STOP_WAIT).await;
        match served {
            Ok(Ok(Ok(()))) => {}
            Ok(Ok(Err(err))) => tracing::warn!("serving ended with an error: {err}"),
            Ok(Err(err)) => tracing::warn!("serving failed: {err}"),
            Err(_) => {
                tracing::warn!("requests still running after {} s end with the server, unfinished", STOP_WAIT.as_secs())
            }
        }
        // The queue gives its jobs their own wait, and says if any were
        // left; this one is longer, to let it record their ends.
        match worked {
            Ok(Ok(())) => {}
            Ok(Err(err)) => tracing::warn!("the job queue failed: {err}"),
            Err(_) => tracing::warn!("the job queue didn't stop within {} s", JOBS_STOP_WAIT.as_secs()),
        }
        opening.abort();
        checking.abort();
        stop_watching_locations(&stop_watching, &mut watching).await;
        // Before the transcoder, whose jobs the sessions end.
        stop_playback_sessions(&stop_playback, &mut playing).await;
        // Recordings under way are paused, taken up at the next start.
        stop_recordings(&mut recorded).await;
        // Its last minute is kept before the database closes; the same
        // stop as the sessions' ends it.
        stop_measuring(&mut measuring).await;
        // After the jobs, which may be waiting on a probe.
        stop_managed_transcoder(&stop_transcoder, &mut transcoding).await;
        close_connections(&connections).await;
        // Writes already finished are safe in SQLite's log whether or not
        // this completes; a query still running ends with the process.
        if restart_after {
            // A restore swaps the database's files at the next start: not
            // while a connection of this run still has them open.
            if tokio::time::timeout(RESTART_CLOSE_WAIT, db.close()).await.is_err() {
                return Err(RunError::Command(format!(
                    "the database was still in use after {} s, so Bosh stopped instead of restarting: start it \
                     again to finish the restore",
                    RESTART_CLOSE_WAIT.as_secs()
                )));
            }
            tracing::info!("Bosh stopped");
            return Ok(Ended::Restart);
        }
        if tokio::time::timeout(CLOSE_WAIT, db.close()).await.is_err() {
            tracing::warn!("the database was still in use after {} s; stopping all the same", CLOSE_WAIT.as_secs());
        }
        tracing::info!("Bosh stopped");
        Ok(Ended::Stopped)
    }));
    // Whatever is still running (requests past the stop's wait) is dropped
    // here, without waiting on it.
    runtime.shutdown_timeout(Duration::from_secs(1));
    result
}

/// Checks the sign-in provider the environment sets, again for a while when
/// it doesn't answer: Docker Compose may be starting both.
async fn check_sign_on(accounts: accounts::Accounts) {
    for wait in [0, 10, 30, 60, 300] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        if accounts.check_configured_provider().await {
            return;
        }
    }
}

/// Discovery's state, as Settings → Other apps shows it.
fn discovery_state(listening: jellyfin::Listening) -> api::DiscoveryState {
    match listening {
        jellyfin::Listening::Starting => api::DiscoveryState::Starting,
        jellyfin::Listening::Off => api::DiscoveryState::Off,
        jellyfin::Listening::On(_) => api::DiscoveryState::Listening,
        jellyfin::Listening::PortTaken => api::DiscoveryState::PortTaken,
        jellyfin::Listening::Failed => api::DiscoveryState::Failed,
        jellyfin::Listening::NotOnIpv4 => api::DiscoveryState::NotOnIpv4,
    }
}

/// Serves only the wait for a backup's keys (`api::gate`) until an
/// administrator gives its passphrase or chooses to go on without, then
/// starts again; a stop ends it there.
async fn wait_for_keys(
    config: &Config,
    data: &std::path::Path,
    context: &Context,
    checked: backups::Checked,
    stop: &mut std::pin::Pin<&mut impl Future<Output = ()>>,
) -> Result<Ended, RunError> {
    let listener =
        tokio::net::TcpListener::bind(config.listen).await.map_err(|err| RunError::Listen(config.listen, err))?;
    let listen = listener.local_addr().unwrap_or(config.listen);
    let gate = backups::restore::Gate::new(context.random());
    let code = gate.code();
    let (done, mut unlocked) = tokio::sync::watch::channel(false);
    let router = api::gate::router(Arc::new(api::gate::KeysGate::new(data.to_owned(), checked, gate, COMMIT, done)));
    let mut ending = unlocked.clone();
    let was_unlocked = unlocked.clone();
    // No proxy is named while the keys are locked (the list is in the
    // database), and the home is told by its address alone.
    let serving = api::serving::serve(
        listener,
        router,
        async move {
            let _ = ending.wait_for(|&done| done).await;
        },
        api::serving::Peer::by_address,
    );
    tracing::warn!(
        "Bosh started from a backup copied into place, and its keys are missing. Unlock them with the backup's \
         passphrase: POST {{\"code\": \"{code}\", \"passphrase\": \"…\"}} to {}/api/v1/auth/setup/keys (with the \
         header X-Requested-With: web), or \
         {{\"code\": \"{code}\", \"without_keys\": true}} to go on without them (a restart makes a new code). \
         Or stop Bosh, put the old bosh.db back, and run `bosh restore <the backup>`, which asks for the passphrase.",
        origin(listen)
    );
    tokio::pin!(serving);
    tokio::select! {
        // First: unlocking also ends serving, which mustn't read as a failure.
        biased;
        _ = unlocked.wait_for(|&done| done) => {
            let _ = tokio::time::timeout(STOP_WAIT, &mut serving).await;
            Ok(Ended::Restart)
        }
        () = &mut *stop => {
            tracing::info!("Bosh stopped while it waited for the backup's keys");
            Ok(Ended::Stopped)
        }
        served = &mut serving => match served {
            Ok(()) if *was_unlocked.borrow() => Ok(Ended::Restart),
            Ok(()) => Err(RunError::Serve(io::Error::other("it ended by itself"))),
            Err(err) => Err(RunError::Serve(err)),
        },
    }
}

/// Stops watching locations, its watches with it; past a short wait, it's
/// left to end with the process.
async fn stop_watching_locations(stop: &tokio::sync::watch::Sender<bool>, watching: &mut tokio::task::JoinHandle<()>) {
    let _ = stop.send(true);
    if tokio::time::timeout(Duration::from_secs(5), &mut *watching).await.is_err() {
        tracing::warn!("watching locations didn't stop within 5 s");
        watching.abort();
    }
}

/// The managed transcoder, as the configuration says: working in
/// `transcode/` in the data folder, logging to `logs/transcoder.log`.
fn managed_transcoder(config: &Config, data: &std::path::Path, clock: Arc<dyn context::Clock>) -> playback::Managed {
    let mut managed = playback::Managed::new(
        config.transcoder.clone(),
        data.join("transcode"),
        Arc::new(logging::transcoder_log(data, clock)),
    );
    for (var, path) in [("BOSH_FFMPEG", &config.ffmpeg), ("BOSH_FFPROBE", &config.ffprobe)] {
        if let Some(path) = path {
            managed.env.push((var.into(), path.into()));
        }
    }
    managed
}

/// Gives the transcoder its levels while an area of it logs more, and
/// again to a transcoder started meanwhile (ops.md#logs).
async fn keep_transcoder_levels(levels: logs::Levels, transcoders: playback::Transcoders) {
    let (mut filters, mut current) = (levels.transcoder_filter(), transcoders.changes());
    // What the transcoder now has, as far as the server knows.
    let mut told: Option<(playback::Transcoder, String)> = None;
    let mut warned: Option<String> = None;
    loop {
        let filter = filters.borrow_and_update().clone();
        let transcoder = current.borrow_and_update().clone();
        let mut retry = false;
        if let Some(transcoder) = transcoder {
            let new = told.as_ref().is_none_or(|(t, _)| !t.same_as(&transcoder));
            let changed = told.as_ref().is_none_or(|(_, f)| *f != filter);
            // A new one starts at its own levels: told only what's raised.
            let tell = (new && filter != levels.transcoder_configured()) || (!new && changed);
            match if tell { transcoder.set_log_filter(&filter).await } else { Ok(()) } {
                Ok(()) => {
                    told = Some((transcoder, filter));
                    warned = None;
                }
                Err(err) => {
                    // Told again shortly: it keeps its old levels meanwhile.
                    // Said once for each filter, not at every try.
                    if warned.as_deref() != Some(filter.as_str()) {
                        tracing::warn!("the transcoder's log levels can't be changed: {err}");
                        warned = Some(filter.clone());
                    }
                    retry = true;
                }
            }
        } else {
            told = None;
        }
        tokio::select! {
            changed = filters.changed() => if changed.is_err() { return },
            changed = current.changed() => if changed.is_err() { return },
            () = tokio::time::sleep(std::time::Duration::from_secs(10)), if retry => {}
        }
    }
}

/// Tells the queue whether anyone watches, film or channel, as sessions
/// start and end: Idle work waits meanwhile (scanning.md#background-work).
async fn tell_jobs_when_playing(jobs: jobs::Jobs, playback: playback::Playback, tuning: live::tuning::Tuning) {
    let (mut films, mut channels) = (playback.changes(), tuning.changes());
    loop {
        jobs.playing(playback.sessions() + tuning.sessions() > 0);
        tokio::select! {
            got = films.recv() => if matches!(got, Err(tokio::sync::broadcast::error::RecvError::Closed)) { return },
            got = channels.recv() => if matches!(got, Err(tokio::sync::broadcast::error::RecvError::Closed)) { return },
        }
    }
}

/// Ends the playback sessions, writing their progress, waiting no longer
/// than [`CLOSE_WAIT`].
async fn stop_playback_sessions(stop: &tokio::sync::watch::Sender<bool>, running: &mut tokio::task::JoinHandle<()>) {
    stop.send_replace(true);
    if tokio::time::timeout(CLOSE_WAIT, running).await.is_err() {
        tracing::warn!("playback sessions still ending after {} s are left", CLOSE_WAIT.as_secs());
    }
}

/// Waits for the server's numbers to keep their last minute (the playback
/// stop ends them), no longer than [`CLOSE_WAIT`].
async fn stop_measuring(running: &mut tokio::task::JoinHandle<()>) {
    if tokio::time::timeout(CLOSE_WAIT, &mut *running).await.is_err() {
        tracing::warn!("the server's numbers were still being kept after {} s", CLOSE_WAIT.as_secs());
        running.abort();
    }
}

/// Stops the managed transcoder, waiting no longer than
/// [`TRANSCODER_STOP_WAIT`]; it exits by itself when the server does in any
/// case.
async fn stop_managed_transcoder(stop: &tokio::sync::watch::Sender<bool>, running: &mut tokio::task::JoinHandle<()>) {
    stop.send_replace(true);
    if tokio::time::timeout(TRANSCODER_STOP_WAIT, running).await.is_err() {
        tracing::warn!("the transcoder didn't stop within {} s", TRANSCODER_STOP_WAIT.as_secs());
    }
}

/// Closes the connections to what's outside, waiting no longer than
/// [`CLOSE_WAIT`].
async fn close_connections(connections: &integrations::Connections) {
    if tokio::time::timeout(CLOSE_WAIT, connections.close_all()).await.is_err() {
        tracing::warn!("connections still closing after {} s are left", CLOSE_WAIT.as_secs());
    }
}

/// Sends each change of a connection's health on the event stream, to
/// administrators.
async fn send_health_changes(mut changes: tokio::sync::broadcast::Receiver<integrations::HealthChange>, hub: api::Hub) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match changes.recv().await {
            Ok(change) => {
                if let Ok(serde_json::Value::Object(data)) = serde_json::to_value(&change) {
                    hub.publish(api::Event::new(api::EventType::ConnectionHealth, api::Audience::Administrators, data));
                }
            }
            // Changes missed in a burst: the next check sends the latest.
            Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

/// Waits for recordings under way to pause, after the same stop as the
/// sessions'.
async fn stop_recordings(recorded: &mut tokio::task::JoinHandle<()>) {
    if tokio::time::timeout(STOP_WAIT, recorded).await.is_err() {
        tracing::warn!("Live TV's recordings didn't pause within {} s", STOP_WAIT.as_secs());
    }
}

/// Sends each change to a profile's data on a work on the event stream, to
/// that profile: from the web client, a Jellyfin app, or a play.
async fn send_people_changes(mut changes: tokio::sync::broadcast::Receiver<catalog::PeopleChange>, hub: api::Hub) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match changes.recv().await {
            Ok(change) => {
                // One `work_changed` for each work: the stream keeps many
                // more than a show's episodes.
                for event in api::Event::people(&change) {
                    hub.publish(event);
                }
            }
            // Changes missed in a burst: clients read them next time they ask.
            Err(RecvError::Lagged(missed)) => tracing::warn!("{missed} changes to people's data weren't sent"),
            Err(RecvError::Closed) => return,
        }
    }
}

/// Tells the event stream of rows changed (`home_changed`), however they
/// were changed: the web client, a tool through the Jellyfin-compatible
/// API, or a move from Plex.
async fn send_rows_changes(mut changes: tokio::sync::broadcast::Receiver<Option<uuid::Uuid>>, hub: api::Hub) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match changes.recv().await {
            Ok(rows) => hub.home_changed(rows),
            // Missed in a burst: everyone asks for every home again.
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!("{missed} changes to rows were told as one");
                hub.home_changed(None);
            }
            Err(RecvError::Closed) => return,
        }
    }
}

/// How long works' changes are gathered, from the first, before they're
/// told as one: matching, a refresh and pictures fetched often come
/// together, and each `works_changed` has open pages ask again.
const WORKS_CHANGES_GATHERED: Duration = Duration::from_secs(1);

/// How long after telling of works a move from Plex changed the next are
/// told: it writes them for as long as an hour, and open pages would
/// otherwise ask again every second of it.
const MOVED_WORKS_PACE: Duration = Duration::from_secs(10);

/// Works' changes gathered to be told as one.
#[derive(Default)]
struct WorksChanges {
    /// Every library whose works changed.
    libraries: std::collections::BTreeSet<uuid::Uuid>,
    /// Those whose works matching or a refresh changed, which Jellyfin apps
    /// are told of; pictures change nothing they're told of.
    matched: std::collections::BTreeSet<uuid::Uuid>,
    /// Whether pictures were fetched for works in no library.
    elsewhere: bool,
    box_sets: std::collections::BTreeSet<uuid::Uuid>,
}

impl WorksChanges {
    fn add(&mut self, change: metadata::WorksChange) {
        match change {
            metadata::WorksChange::Library(library) => {
                self.libraries.insert(library);
                self.matched.insert(library);
            }
            metadata::WorksChange::Pictures { libraries, elsewhere } => {
                self.libraries.extend(libraries);
                self.elsewhere |= elsewhere;
            }
            metadata::WorksChange::BoxSet(box_set) => {
                self.box_sets.insert(box_set);
            }
        }
    }

    /// What's told: one `works_changed` naming every library (and for
    /// everyone, when works in none changed), and a `box_set_changed`
    /// for each box set.
    fn events(&self) -> Vec<api::Event> {
        let libraries: Vec<uuid::Uuid> = self.libraries.iter().copied().collect();
        api::Event::works_changed(&libraries, self.elsewhere)
            .into_iter()
            .chain(self.box_sets.iter().map(|box_set| api::Event::box_set_changed(*box_set)))
            .collect()
    }
}

/// Tells `probed` the libraries whose titles' files were probed, as the
/// queue's probes come and go: a title's page shows its files' length,
/// picture and tracks, and the scan that found them ends before they're
/// read. `find` answers as [`catalog::Catalog::libraries_probed_since`]
/// does, asked first with `seen`.
async fn find_probed<F>(
    mut probes: tokio::sync::mpsc::UnboundedReceiver<jobs::QueueChange>,
    mut seen: i64,
    find: impl Fn(i64) -> F,
    probed: tokio::sync::mpsc::UnboundedSender<Vec<uuid::Uuid>>,
) where
    F: Future<Output = Result<(Vec<uuid::Uuid>, i64), catalog::CatalogError>>,
{
    while probes.recv().await.is_some() {
        while probes.try_recv().is_ok() {}
        match find(seen).await {
            Ok((libraries, now)) => {
                seen = now;
                if !libraries.is_empty() && probed.send(libraries).is_err() {
                    return;
                }
            }
            // Looked for again from the same place at the next.
            Err(err) => tracing::warn!("the libraries of files just probed can't be read: {err}"),
        }
    }
}

/// Sends `works_changed` when works matching, a refresh in their
/// language, pictures fetched or files probed changed after their scan, so pages showing
/// works refresh: what comes within [`WORKS_CHANGES_GATHERED`] of the
/// first as one, naming every library; `box_set_changed` for each box set
/// read from the provider; and tells Jellyfin apps of each library matched
/// or refreshed (`LibraryChanged`).
async fn send_works_changes(
    (mut matched, mut fetched, mut refreshed): (
        tokio::sync::mpsc::UnboundedReceiver<metadata::WorksChange>,
        tokio::sync::mpsc::UnboundedReceiver<metadata::WorksChange>,
        tokio::sync::mpsc::UnboundedReceiver<metadata::WorksChange>,
    ),
    mut probed: tokio::sync::mpsc::UnboundedReceiver<Vec<uuid::Uuid>>,
    hub: api::Hub,
    jellyfin: jellyfin::Jellyfin,
) {
    // Files probed are told as pictures fetched are: open pages alone.
    fn looks_otherwise(libraries: Vec<uuid::Uuid>) -> metadata::WorksChange {
        metadata::WorksChange::Pictures { libraries, elsewhere: false }
    }
    loop {
        let mut gathered = WorksChanges::default();
        let first = tokio::select! {
            Some(change) = matched.recv() => change,
            Some(change) = fetched.recv() => change,
            Some(change) = refreshed.recv() => change,
            Some(libraries) = probed.recv() => looks_otherwise(libraries),
            else => return,
        };
        gathered.add(first);
        let gathering = tokio::time::sleep(WORKS_CHANGES_GATHERED);
        tokio::pin!(gathering);
        loop {
            let change = tokio::select! {
                Some(change) = matched.recv() => change,
                Some(change) = fetched.recv() => change,
                Some(change) = refreshed.recv() => change,
                Some(libraries) = probed.recv() => looks_otherwise(libraries),
                // Told then, though every part has gone meanwhile.
                () = &mut gathering => break,
            };
            gathered.add(change);
        }
        for library in &gathered.matched {
            jellyfin.library_changed(*library);
        }
        for event in gathered.events() {
            hub.publish(event);
        }
    }
}

/// Tells which libraries hold the works a move from Plex writes (fields,
/// labels, pictures, dates added): those written together as one, then no
/// sooner than [`MOVED_WORKS_PACE`] after. The move edits shared works, so
/// `holding` finds every library with them, those outside the move too.
async fn send_moved_works<F>(
    mut moved: tokio::sync::mpsc::UnboundedReceiver<uuid::Uuid>,
    holding: impl Fn(Vec<uuid::Uuid>) -> F,
    tell: impl Fn(catalog::Holding),
) where
    F: Future<Output = Result<catalog::Holding, catalog::CatalogError>>,
{
    let mut works = std::collections::BTreeSet::new();
    loop {
        if works.is_empty() {
            let Some(work) = moved.recv().await else { return };
            works.insert(work);
        }
        tokio::time::sleep(WORKS_CHANGES_GATHERED).await;
        while let Ok(work) = moved.try_recv() {
            works.insert(work);
        }
        match holding(works.iter().copied().collect()).await {
            Ok(found) => {
                works.clear();
                tell(found);
            }
            // Kept, to be told with the next.
            Err(err) => {
                tracing::warn!("couldn't find the libraries a move changed, so they're looked for again: {err}")
            }
        }
        tokio::time::sleep(MOVED_WORKS_PACE).await;
    }
}

/// Ends the sessions playing what their profile's limits no longer let
/// through, once matching, a refresh or a scan has changed works (their
/// ratings among them): a scan as soon as it has written its NFOs, or as
/// it ends when it wrote none, and a move from Plex as it has written a
/// library's ratings and labels. Changes that come together are checked
/// once; pictures fetched change no rating and aren't.
async fn end_what_ratings_keep_out(
    (mut matched, mut refreshed, mut scanned, mut nfos): (
        tokio::sync::mpsc::UnboundedReceiver<metadata::WorksChange>,
        tokio::sync::mpsc::UnboundedReceiver<metadata::WorksChange>,
        tokio::sync::mpsc::UnboundedReceiver<scan::ScanChange>,
        tokio::sync::mpsc::UnboundedReceiver<scan::NfosWritten>,
    ),
    mut moved: tokio::sync::mpsc::UnboundedReceiver<uuid::Uuid>,
    api: api::Api,
) {
    // The library whose ratings a change may have changed: pictures
    // fetched and box sets read change none, and a scan's end none when what its NFOs said
    // was told as written.
    fn of_works(change: metadata::WorksChange) -> Option<uuid::Uuid> {
        match change {
            metadata::WorksChange::Library(library) => Some(library),
            metadata::WorksChange::Pictures { .. } | metadata::WorksChange::BoxSet(_) => None,
        }
    }
    fn of_scan(change: scan::ScanChange) -> Option<uuid::Uuid> {
        (!change.running && !change.nfos_told).then_some(change.library)
    }
    loop {
        let mut libraries: Vec<uuid::Uuid> = Vec::new();
        let first = tokio::select! {
            Some(change) = matched.recv() => of_works(change),
            Some(change) = refreshed.recv() => of_works(change),
            // An NFO's rating may have changed.
            Some(written) = nfos.recv() => Some(written.library),
            // A scan's end, however it ended.
            Some(change) = scanned.recv() => of_scan(change),
            // A move's ratings and labels.
            Some(library) = moved.recv() => Some(library),
            else => return,
        };
        libraries.extend(first);
        loop {
            let next = if let Ok(change) = matched.try_recv() {
                of_works(change)
            } else if let Ok(change) = refreshed.try_recv() {
                of_works(change)
            } else if let Ok(change) = scanned.try_recv() {
                of_scan(change)
            } else if let Ok(written) = nfos.try_recv() {
                Some(written.library)
            } else if let Ok(library) = moved.try_recv() {
                Some(library)
            } else {
                break;
            };
            libraries.extend(next);
        }
        libraries.sort_unstable();
        libraries.dedup();
        if !libraries.is_empty() {
            api.end_what_isnt_seen_in(&libraries).await;
        }
    }
}

/// Tells Jellyfin apps what changed in each library the web client's
/// events say may have (its collections changed, or only its rows moved),
/// as `LibraryChanged`, when the catalog counted a change there.
async fn tell_jellyfin_library_changes(
    mut changes: tokio::sync::broadcast::Receiver<uuid::Uuid>,
    jellyfin: jellyfin::Jellyfin,
) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match changes.recv().await {
            Ok(library) => jellyfin.library_may_have_changed(library),
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!("{missed} libraries' changes weren't told to Jellyfin apps")
            }
            Err(RecvError::Closed) => return,
        }
    }
}

/// Sends each scan's start and end on the event stream, to those who see
/// its library, and tells Jellyfin apps of its library at its end. One that
/// may have changed titles also sends one `works_changed`, naming its
/// library and every other that holds some of the same, and tells the apps
/// of those too.
async fn send_scan_changes(
    mut changes: tokio::sync::mpsc::UnboundedReceiver<scan::ScanChange>,
    hub: api::Hub,
    jellyfin: jellyfin::Jellyfin,
) {
    while let Some(change) = changes.recv().await {
        for library in scan_libraries(&change) {
            jellyfin.library_changed(library);
        }
        for event in scan_events(&change) {
            hub.publish(event);
        }
    }
}

/// The libraries a scan's end tells Jellyfin apps of: its own, whatever it
/// found, then the others whose titles it may have changed. Those are told
/// even when the catalog counted nothing there, as it counts a lost copy
/// only in the library that lost it.
fn scan_libraries(change: &scan::ScanChange) -> impl Iterator<Item = uuid::Uuid> {
    let others = change.titles.iter().copied().filter(|library| *library != change.library);
    (!change.running).then_some(change.library).into_iter().chain(others)
}

/// What a scan's start or end is told by.
fn scan_events(change: &scan::ScanChange) -> impl Iterator<Item = api::Event> {
    std::iter::once(api::Event::scan(change)).chain(api::Event::works_changed(&change.titles, false))
}

/// When the server is told to stop: Ctrl-C, or SIGTERM on Unix (a service
/// stop, `docker stop`). The handlers are in place when this returns.
#[cfg(unix)]
fn stop_signal() -> impl Future<Output = ()> {
    use tokio::signal::unix::{SignalKind, signal};
    let term = signal(SignalKind::terminate());
    let int = signal(SignalKind::interrupt());
    async move {
        match (term, int) {
            (Ok(mut term), Ok(mut int)) => {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = int.recv() => {}
                }
            }
            (term, int) => {
                let err = term.err().or(int.err()).map(|err| err.to_string()).unwrap_or_default();
                tracing::warn!("can't listen for SIGTERM or SIGINT ({err}); trying Ctrl-C alone");
                ctrl_c().await;
            }
        }
    }
}

#[cfg(not(unix))]
fn stop_signal() -> impl Future<Output = ()> {
    ctrl_c()
}

/// Ctrl-C; never, if it can't be listened for.
async fn ctrl_c() {
    if let Err(err) = tokio::signal::ctrl_c().await {
        tracing::warn!("can't listen for Ctrl-C: {err}");
        std::future::pending::<()>().await;
    }
}

/// The web client's setup page with the code filled in, as the log shows
/// it. A server listening on every address is reached at `localhost`; the
/// port is the one it listens on, which Docker's or a proxy's may differ
/// from.
fn setup_link(listen: SocketAddr, code: &str) -> String {
    format!("{}/setup?code={code}", origin(listen))
}

/// Where the server answers, from this computer: `http://localhost:8096`.
fn origin(listen: SocketAddr) -> String {
    let port = listen.port();
    let at = match listen {
        _ if listen.ip().is_unspecified() => format!("localhost:{port}"),
        // A zone is written `%25` in an address (RFC 6874).
        SocketAddr::V6(v6) if v6.scope_id() != 0 => format!("[{}%25{}]:{port}", v6.ip(), v6.scope_id()),
        _ => listen.to_string(),
    };
    format!("http://{at}")
}

/// The integrations this build has: Live TV's, Radarr and Sonarr as its
/// features say.
fn built_integrations(context: &Context) -> Vec<Arc<dyn integrations::Integration>> {
    #[cfg_attr(
        not(any(
            feature = "m3u",
            feature = "xtream",
            feature = "hdhomerun",
            feature = "xmltv",
            feature = "schedulesdirect",
            feature = "radarr",
            feature = "sonarr"
        )),
        expect(unused_mut, reason = "nothing more to add in a build without Live TV's, Radarr or Sonarr")
    )]
    let mut built: Vec<Arc<dyn integrations::Integration>> = vec![
        Arc::new(notifications::notifier::Service("ntfy")),
        Arc::new(notifications::notifier::Service("discord")),
        Arc::new(smtp::Smtp),
        Arc::new(sources_local::Local),
        Arc::new(metadata_tmdb::Tmdb::default()),
    ];
    #[cfg(feature = "m3u")]
    built.push(Arc::new(live_m3u::M3u));
    #[cfg(feature = "xtream")]
    built.push(Arc::new(live_xtream::Xtream));
    #[cfg(feature = "hdhomerun")]
    built.push(Arc::new(live_hdhomerun::Hdhomerun::default()));
    #[cfg(feature = "xmltv")]
    built.push(Arc::new(live_xmltv::Xmltv));
    #[cfg(feature = "schedulesdirect")]
    built.push(Arc::new(schedulesdirect::SchedulesDirect::new(context.clone())));
    #[cfg(not(feature = "schedulesdirect"))]
    let _ = context;
    #[cfg(feature = "radarr")]
    built.push(Arc::new(radarr::Radarr));
    #[cfg(feature = "sonarr")]
    built.push(Arc::new(sonarr::Sonarr));
    built
}

/// How this build finds tuners on the local network.
fn tuner_discovery() -> Vec<Arc<dyn live_api::Discover>> {
    #[cfg(feature = "hdhomerun")]
    let discover: Vec<Arc<dyn live_api::Discover>> = vec![Arc::new(live_hdhomerun::Discovery::default())];
    #[cfg(not(feature = "hdhomerun"))]
    let discover: Vec<Arc<dyn live_api::Discover>> = Vec::new();
    discover
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trusted_proxies_flag_is_the_flags_wherever_its_given() {
        for args in [&["bosh", "--trusted-proxies", "::1"][..], &["bosh", "run", "--trusted-proxies", "::1"]] {
            let cli = Cli::read(Cli::command().try_get_matches_from(args).unwrap());
            assert_eq!(cli.flags.trusted_proxies.as_deref(), Some("::1"), "{args:?}");
            assert!(!cli.flags.trusted_proxies_from_env, "{args:?}");
        }
    }

    #[test]
    fn the_setup_link_fills_in_the_code() {
        let link = |at: &str| setup_link(at.parse().unwrap(), "ABCD-EFGH-JKLM");
        assert_eq!(link("0.0.0.0:2674"), "http://localhost:2674/setup?code=ABCD-EFGH-JKLM");
        assert_eq!(link("[::]:2674"), "http://localhost:2674/setup?code=ABCD-EFGH-JKLM");
        assert_eq!(link("192.168.1.20:2674"), "http://192.168.1.20:2674/setup?code=ABCD-EFGH-JKLM");
        assert_eq!(link("[::1]:8080"), "http://[::1]:8080/setup?code=ABCD-EFGH-JKLM");
        assert_eq!(link("[fe80::1%2]:2674"), "http://[fe80::1%252]:2674/setup?code=ABCD-EFGH-JKLM");
    }

    /// A move writes works for an hour: open pages hear of all of them, at
    /// a pace, and of those a failed lookup missed with the next.
    #[tokio::test(start_paused = true)]
    async fn works_a_move_writes_are_told_at_a_pace() {
        let (send, moved) = tokio::sync::mpsc::unbounded_channel();
        let (told, mut heard) = tokio::sync::mpsc::unbounded_channel();
        let asked = std::sync::atomic::AtomicU32::new(0);
        let telling = tokio::spawn(send_moved_works(
            moved,
            move |works| {
                let fails = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
                async move {
                    if fails {
                        return Err(catalog::CatalogError::from(sqlx::Error::PoolTimedOut));
                    }
                    Ok(catalog::Holding { libraries: works, elsewhere: false })
                }
            },
            move |holding| told.send(holding.libraries).unwrap(),
        ));
        for n in 0..300 {
            send.send(uuid::Uuid::from_u128(n)).unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        drop(send);
        telling.await.unwrap();
        let mut times = 0;
        let mut all = Vec::new();
        while let Some(works) = heard.recv().await {
            times += 1;
            all.extend(works);
        }
        assert_eq!(all, Vec::from_iter((0..300).map(uuid::Uuid::from_u128)), "each once");
        assert_eq!(times, 3, "in 30 seconds, the first lookup having failed");
    }

    /// A probe ends after the scan that found its file: its libraries are
    /// told then, once, and those a failed lookup missed at the next.
    #[tokio::test]
    async fn libraries_whose_files_were_probed_are_told() {
        let library = uuid::Uuid::from_u128(1);
        let (send, probes) = tokio::sync::mpsc::unbounded_channel();
        let (probed, mut told) = tokio::sync::mpsc::unbounded_channel();
        let (asked, mut asks) = tokio::sync::mpsc::unbounded_channel();
        let lookups = std::sync::atomic::AtomicU32::new(0);
        let finding = tokio::spawn(find_probed(
            probes,
            5,
            move |seen| {
                asked.send(seen).unwrap();
                let fails = lookups.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
                async move {
                    if fails {
                        return Err(catalog::CatalogError::from(sqlx::Error::PoolTimedOut));
                    }
                    Ok((if seen == 5 { vec![library] } else { Vec::new() }, 9))
                }
            },
            probed,
        ));
        for seen in [5, 5, 9] {
            send.send(jobs::QueueChange { kind: "probe".into(), subject: String::new() }).unwrap();
            assert_eq!(asks.recv().await, Some(seen));
        }
        drop(send);
        finding.await.unwrap();
        assert_eq!(told.recv().await, Some(vec![library]));
        assert_eq!(told.recv().await, None, "nothing probed since isn't told");
    }

    /// A scan's end is always told; what shows titles is told only when it
    /// may have changed some, once, naming every library that shows them.
    #[test]
    fn a_scans_end_tells_of_titles_only_when_it_may_have_changed_some() {
        let (a, b) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2));
        let change = |running, titles| {
            let location = uuid::Uuid::from_u128(9);
            scan::ScanChange { library: a, location, running, nfos_told: false, titles }
        };
        let told =
            |running, titles| scan_events(&change(running, titles)).map(|e| format!("{e:?}")).collect::<Vec<_>>();
        for (running, kind) in [(true, "ScanStarted"), (false, "ScanFinished")] {
            let events = told(running, Vec::new());
            assert!(events.len() == 1 && events[0].contains(kind), "{events:?}");
        }
        let events = told(false, vec![a, b]);
        assert_eq!(events.len(), 2, "{events:?}");
        assert!(events[0].contains("ScanFinished") && !events[0].contains(&b.to_string()), "{}", events[0]);
        assert!(events[1].contains("WorksChanged") && events[1].contains("everyone: false"), "{}", events[1]);
        assert!(events[1].contains(&a.to_string()) && events[1].contains(&b.to_string()), "{}", events[1]);

        // Jellyfin apps: of the library scanned at every end, and of the others with it.
        let apps = |running, titles| scan_libraries(&change(running, titles)).collect::<Vec<_>>();
        assert!(apps(true, Vec::new()).is_empty());
        assert_eq!(apps(false, Vec::new()), [a]);
        assert_eq!(apps(false, vec![a, b]), [a, b]);
    }

    #[test]
    fn works_changes_that_come_together_are_told_once() {
        let (a, b, set) = (uuid::Uuid::from_u128(1), uuid::Uuid::from_u128(2), uuid::Uuid::from_u128(3));
        let mut gathered = WorksChanges::default();
        gathered.add(metadata::WorksChange::Library(a));
        gathered.add(metadata::WorksChange::Pictures { libraries: vec![a, b], elsewhere: false });
        gathered.add(metadata::WorksChange::Pictures { libraries: vec![b], elsewhere: false });
        gathered.add(metadata::WorksChange::BoxSet(set));
        gathered.add(metadata::WorksChange::BoxSet(set));
        let events: Vec<String> = gathered.events().iter().map(|e| format!("{e:?}")).collect();
        assert_eq!(events.len(), 2, "one works_changed, one box_set_changed: {events:?}");
        assert!(events[0].contains("WorksChanged") && events[0].contains("everyone: false"), "{}", events[0]);
        assert!(events[0].contains(&a.to_string()) && events[0].contains(&b.to_string()), "{}", events[0]);
        assert!(events[1].contains("BoxSetChanged"), "{}", events[1]);
        assert_eq!(gathered.matched.into_iter().collect::<Vec<_>>(), [a], "Jellyfin apps hear of what was matched");

        let mut elsewhere = WorksChanges::default();
        elsewhere.add(metadata::WorksChange::Pictures { libraries: Vec::new(), elsewhere: true });
        let events: Vec<String> = elsewhere.events().iter().map(|e| format!("{e:?}")).collect();
        assert!(events.len() == 1 && events[0].contains("everyone: true"), "{events:?}");
    }
}
