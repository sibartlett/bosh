//! The server's own HTTP API ([api.md](../../../specs/api.md)): its routes,
//! the OpenAPI document made from them, and the event stream.
//!
//! So far it answers health ([ops.md](../../../specs/ops.md#health)), what
//! the server is (`/api/v1/server`), its OpenAPI document, the event
//! stream, and signing in; each part's routes join as the part is built. Every answer
//! carries the security headers, `Cache-Control: no-store` unless a route
//! says otherwise, and an `X-Request-Id`; errors have the one shape in
//! [`ApiError`].

/// The value of a `Result<_, Box<Response>>`, or its answer, returned.
macro_rules! take {
    ($e:expr) => {
        match $e {
            Ok(value) => value,
            Err(response) => return *response,
        }
    };
}

/// Logs what went wrong at the error level, as the module that calls it
/// (so the line keeps its area), and answers 500 with the message `key`.
macro_rules! internal_error {
    ($key:expr, $($log:tt)+) => {{
        ::tracing::error!($($log)+);
        ::axum::response::IntoResponse::into_response($crate::error::ApiError::new(
            $crate::error::ErrorCode::Internal,
            $key,
        ))
    }};
}

/// The request's session, as the household's rules take who asks, or the
/// answer that it has none: for routes that are the web client's
/// session's only.
macro_rules! with_session {
    ($state:expr, $headers:expr) => {
        take!($crate::auth::session(&$state, &$headers).await)
    };
}

mod activity;
mod address;
mod apps;
mod artwork;
mod auth;
mod automation;
mod away_check;
mod background;
pub mod backups;
mod box_sets;
mod casting;
mod collections;
mod compress;
mod connections;
mod downloads;
mod email;
mod erased;
mod error;
pub mod events;
mod follows;
pub mod gate;
mod history;
mod household;
mod invitations;
mod language;
mod layers;
mod libraries;
mod live_recordings;
mod live_tv;
mod live_watch;
mod location_info;
mod manage;
pub mod moving_in;
mod my_list;
mod needs_match;
mod network;
mod not_here;
mod notices;
mod paging;
mod passkeys;
mod people;
mod pictures;
mod places;
mod play;
mod playlists;
mod problems;
mod profile_limits;
mod push;
mod queue;
mod quick_connect;
mod related;
mod remote;
mod requests;
mod requests_rows;
#[cfg(feature = "schedulesdirect")]
mod schedules_direct;
mod search;
mod server_logs;
mod server_numbers;
pub mod serving;
mod set_by;
mod settings;
mod setup;
mod show_marks;
mod shows;
mod sign_ins;
mod sso;
mod tailscale;
mod task_runs;
mod tasks;
mod trusted_proxies;
mod two_step;
mod watched;
mod web;
mod works;

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use accounts::Accounts;
use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use catalog::Catalog;
use context::Context;
use db::Db;
use integrations::Connections;
use serde::Serialize;
use tokio::net::TcpListener;
use tokio::sync::watch;
use utoipa::{OpenApi, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use uuid::Uuid;

use crate::erased::routes;

pub use auth::{SESSION_COOKIE, SessionAuth, UNCHECKED_AT_MOST};
pub use error::{ApiError, ErrorCode};
pub use events::{Audience, Event, EventType, Hub};
pub use quick_connect::{DiscoveryState, DiscoveryStateOf};

/// The API versions this server answers.
pub const API_VERSIONS: &[&str] = &["v1"];
/// Request bodies' limit, unless a route says more.
pub const BODY_LIMIT: usize = 1024 * 1024;
/// How long a request may run before it answers `503`, unless its route
/// says it takes longer (streams).
pub const REQUEST_TIME_LIMIT: Duration = Duration::from_secs(30);
/// What asking to play may take: starting a stream waits on the
/// transcoder's job, up to a minute for a copy, and another copy may be
/// tried.
pub const PLAY_TIME_LIMIT: Duration = Duration::from_secs(150);
/// What casting may take: the device plays within 3 minutes, or the cast
/// stops ([`cast::CAST_WITHIN`]).
pub const CAST_TIME_LIMIT: Duration = Duration::from_secs(200);
/// How long `/health/ready` waits for the database.
const READY_WAIT: Duration = Duration::from_secs(2);
/// How long who manages a profile's downloads is kept for its progress
/// before being read again.
const MANAGERS_KEPT: Duration = Duration::from_secs(10);

/// Who a request is from: a profile of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Viewer {
    pub account: Uuid,
    pub profile: Uuid,
    pub admin: bool,
}

/// Who's signed in, with the session it is, as [`Auth::signed_in`] tells.
pub type SignedInAs<'a> = Pin<Box<dyn Future<Output = Option<(Viewer, Option<Uuid>)>> + Send + 'a>>;

/// Works out who a request is from, from its cookie or token: the server
/// uses [`SessionAuth`]; tests may stand in their own.
pub trait Auth: Send + Sync + 'static {
    fn viewer<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>>;

    /// Whether the request's sign-in may use administration now: an
    /// administrator's session with administration confirmed recently
    /// (accounts.md#confirming-for-administration), which this use keeps
    /// confirmed. Asked once [`Auth::viewer`] found an administrator; a
    /// stand-in that confirms nothing says yes.
    fn confirmed<'a>(&'a self, headers: &'a HeaderMap) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>> {
        let _ = headers;
        Box::pin(std::future::ready(true))
    }

    /// As [`Auth::confirmed`], without counting as administration's use:
    /// for what a client reads again every few seconds (Activity), which
    /// isn't someone using it. `Err` when it can't be told now (the
    /// database didn't answer), which isn't administration unconfirmed. By
    /// default it asks [`Auth::confirmed`], so a stand-in that says no
    /// there says no here; one whose `confirmed` counts as use overrides
    /// this too.
    fn confirmation_held<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = Result<bool, ()>> + Send + 'a>> {
        Box::pin(async move { Ok(self.confirmed(headers).await) })
    }

    /// [`Auth::viewer`], with the session it is, for what ends with it (what
    /// it plays, a push subscription); `None` for a token, or a stand-in's
    /// sign-in.
    fn signed_in<'a>(&'a self, headers: &'a HeaderMap) -> SignedInAs<'a> {
        Box::pin(async move { self.viewer(headers).await.map(|viewer| (viewer, None)) })
    }

    /// Who the request's sign-in is for now, for a connection that checks
    /// it still holds (the remote socket): counting as its use when `used`
    /// (the client asked for something), else not, so an idle connection
    /// doesn't keep it alive. `Err` when it can't be told now (the database
    /// didn't answer), which isn't a sign-in that ended.
    fn check<'a>(
        &'a self,
        headers: &'a HeaderMap,
        used: bool,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Viewer>, ()>> + Send + 'a>> {
        let _ = used;
        Box::pin(async move { Ok(self.viewer(headers).await) })
    }
}

/// No one is ever signed in.
pub struct NoAccounts;

impl Auth for NoAccounts {
    fn viewer<'a>(&'a self, _: &'a HeaderMap) -> Pin<Box<dyn Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(None))
    }
}

/// The API: its state, its routes, and stopping. Cheap to clone.
#[derive(Clone)]
pub struct Api {
    state: AppState,
}

#[derive(Clone)]
pub(crate) struct AppState(Arc<Inner>);

/// Each page's latest choices of appearance taken, by profile, session and
/// page; and how many changes have been taken, to tell which page's came
/// last.
#[derive(Default)]
pub(crate) struct ChoiceOrders {
    pages: HashMap<(Uuid, Uuid, Uuid), ChoicesTaken>,
    /// The pages by their last change taken, oldest first.
    by_last: std::collections::BTreeMap<u64, (Uuid, Uuid, Uuid)>,
    taken: u64,
}

/// A page's latest choices of appearance taken: the number of the last
/// that set the theme, the font set and the text size, and which change
/// taken (of all pages') was its last.
struct ChoicesTaken {
    parts: [u64; 3],
    last: u64,
}

impl ChoiceOrders {
    /// The number of the page's last choice taken that set the theme, the
    /// font set and the text size; 0 for none.
    pub(crate) fn standing(&self, page: &(Uuid, Uuid, Uuid)) -> [u64; 3] {
        self.pages.get(page).map(|t| t.parts).unwrap_or_default()
    }

    /// The page's choice `n` was taken, setting `parts` (the theme, the font
    /// set, the text size). At most `kept` pages are kept: the one whose
    /// last change is oldest goes first, as it's likely closed.
    pub(crate) fn take(&mut self, page: (Uuid, Uuid, Uuid), n: u64, parts: [bool; 3], kept: usize) {
        if self.pages.len() >= kept
            && !self.pages.contains_key(&page)
            && let Some((_, oldest)) = self.by_last.pop_first()
        {
            self.pages.remove(&oldest);
        }
        self.taken += 1;
        let last = self.taken;
        let set = self.pages.entry(page).or_insert(ChoicesTaken { parts: [0; 3], last });
        self.by_last.remove(&set.last);
        set.last = last;
        self.by_last.insert(last, page);
        for (part, changed) in set.parts.iter_mut().zip(parts) {
            if changed {
                *part = (*part).max(n);
            }
        }
    }
}

#[cfg(test)]
mod choice_orders {
    use super::*;

    #[test]
    fn the_page_whose_last_change_is_oldest_makes_way() {
        let page = |n: u128| (Uuid::nil(), Uuid::nil(), Uuid::from_u128(n));
        let mut orders = ChoiceOrders::default();
        orders.take(page(1), 4, [true, false, false], 2);
        orders.take(page(2), 1, [false, true, false], 2);
        // Page 1 chooses again: page 2's change is the oldest now.
        orders.take(page(1), 5, [false, false, true], 2);
        assert_eq!(orders.standing(&page(1)), [4, 0, 5]);
        orders.take(page(3), 1, [true, true, true], 2);
        assert_eq!(orders.standing(&page(2)), [0, 0, 0], "page 2 made way");
        assert_eq!(orders.standing(&page(1)), [4, 0, 5], "page 1 kept");
        assert_eq!(orders.standing(&page(3)), [1, 1, 1]);
        // A later choice of a part is kept over an earlier one taken after it.
        orders.take(page(3), 0, [true, false, false], 2);
        assert_eq!(orders.standing(&page(3)), [1, 1, 1]);
        assert_eq!((orders.pages.len(), orders.by_last.len()), (2, 2));
    }
}

/// What answers in front of the API, given its router: see
/// [`Api::with_front`].
pub type Front = Arc<dyn Fn(Router) -> Router + Send + Sync>;

pub(crate) struct Inner {
    pub(crate) context: Context,
    db: Db,
    pub(crate) hub: Hub,
    /// What remotes play on and control: the account's players now, cast
    /// devices later ([`Api::targets`]).
    pub(crate) targets: targets::Targets,
    /// How often a remote socket checks its sign-in: set by
    /// [`Api::with_session_check`].
    session_check: OnceLock<Duration>,
    /// How long a remote's player has to answer a command: set by
    /// [`Api::with_answer_window`].
    answer_window: OnceLock<Duration>,
    pub(crate) auth: Arc<dyn Auth>,
    pub(crate) accounts: Accounts,
    /// What each profile may see and play: its limits, within its main
    /// profile's.
    pub(crate) seer: limits::Seer,
    pub(crate) catalog: Catalog,
    /// Search over the catalog, with its index of slips.
    pub(crate) search: catalog::Search,
    pub(crate) mail: smtp::Mail,
    pub(crate) notifier_changes: tokio::sync::Mutex<()>,
    pub(crate) connections: Connections,
    /// Radarr's and Sonarr's webhooks: set by [`Api::with_hooks`].
    pub(crate) hooks: OnceLock<::automation::Hooks>,
    /// Where the server listens, for the addresses others call it by
    /// (a webhook's): set by [`Api::with_listening`].
    pub(crate) listening: OnceLock<std::net::SocketAddr>,
    /// Requests and wants through Radarr and Sonarr: set by
    /// [`Api::with_automation`].
    pub(crate) automation: OnceLock<::automation::Automation>,
    pub(crate) jobs: jobs::Jobs,
    /// The turns browsing's large answers take to be compressed.
    pub(crate) gzips: compress::Gzips,
    /// The commit the server was built from: set by [`Api::with_commit`].
    commit: OnceLock<&'static str>,
    /// Where pictures are: set by [`Api::with_blobs`].
    pub(crate) blobs: OnceLock<metadata::Blobs>,
    /// Fetches pictures as an administrator waits: set by
    /// [`Api::with_fetcher`].
    pub(crate) fetcher: OnceLock<Arc<metadata::Fetcher>>,
    /// Set once the server has playback ([`Api::with_playback`]).
    pub(crate) playback: OnceLock<playback::Playback>,
    /// The server's numbers, for Activity ([`Api::with_machine`]).
    pub(crate) machine: OnceLock<playback::Machine>,
    /// The looks at free space under way.
    pub(crate) disk_looks: server_numbers::DiskLooks,
    /// Seek previews, made in the background ([`Api::with_previews`]).
    pub(crate) previews: OnceLock<Arc<playback::Previews>>,
    /// Converted downloads and their queue ([`Api::with_downloads`]).
    pub(crate) downloads: OnceLock<playback::Downloads>,
    /// Downloads' files being sent, which end with their sign-ins
    /// ([`Api::end_with_sign_ins`]).
    pub(crate) sent_to: playback::SentTo,
    /// Web push, for notifications and download reminders ([`Api::with_push`]).
    pub(crate) push: OnceLock<notifications::Push>,
    /// The logs and their levels, for Settings → Logs ([`Api::with_logs`]).
    pub(crate) logs: OnceLock<server_logs::LogsState>,
    /// Set once the server casts ([`Api::with_casting`]).
    pub(crate) casting: OnceLock<cast::Casting>,
    /// Set once the server places addresses ([`Api::with_places`]).
    pub(crate) places: OnceLock<::places::Places>,
    /// Live TV: set by [`Api::with_live`].
    pub(crate) live: OnceLock<live::Live>,
    /// Watching channels: set by [`Api::with_tuning`].
    pub(crate) tuning: OnceLock<live::tuning::Tuning>,
    /// Live TV's recordings: set by [`Api::with_recordings`].
    pub(crate) recordings: OnceLock<live::recordings::Recordings>,
    /// The scanner and the watcher, for scans' progress and how each
    /// location finds changes ([`Api::with_scans`]).
    pub(crate) scans: OnceLock<(Arc<scan::Scanner>, Arc<scan::watch::Watcher>)>,
    /// A client for candidates' posters, made when one's first shown.
    pictures: OnceLock<Option<integrations::OutsideClient>>,
    /// What answers in front of the API: set by [`Api::with_front`].
    front: OnceLock<Front>,
    /// The proxies the owner named, whose forwarded headers say who each
    /// request is from: set by [`Api::with_proxies`], none otherwise.
    pub(crate) proxies: OnceLock<proxies::Proxies>,
    /// The local `tailscaled`'s LocalAPI, for signing in on the tailnet:
    /// set by [`Api::with_tailscale`], off otherwise.
    pub(crate) tailscale: OnceLock<::tailscale::LocalApi>,
    pub(crate) peer_paths: tailscale::PeerPaths,
    /// Bosh's address and its checks: set by [`Api::with_away`].
    pub(crate) away: OnceLock<::away::Away>,
    /// Whether discovery answers Jellyfin apps: set by
    /// [`Api::with_discovery`].
    pub(crate) discovery: OnceLock<DiscoveryStateOf>,
    /// Backups and restoring: set by [`Api::with_backups`].
    pub(crate) backups: OnceLock<::backups::Backups>,
    /// Moving in from Plex: set by [`Api::with_moving_in`].
    pub(crate) moving_in: OnceLock<::moving_in::MovingIn>,
    /// Asks the program to restart (after a restore is prepared).
    pub(crate) restart: OnceLock<watch::Sender<bool>>,
    /// Held while a backup to restore from is uploaded: one at a time.
    pub(crate) receiving: tokio::sync::Mutex<()>,
    /// The latest choice of appearance each page of a session made for a
    /// profile, by its number, for the theme, the font set and the text
    /// size: held across the check and the write, so a choice that comes
    /// after a later one never lands over it ([`household::change_profile`]).
    pub(crate) appearance_order: tokio::sync::Mutex<ChoiceOrders>,
    /// The server's language as the catalogs have it, once read
    /// ([`language`]): made here alone, and shared with what else writes
    /// words through [`Api::server_language`].
    server_language: i18n::ServerLanguage,
    pub(crate) stopping: watch::Sender<bool>,
    stop_called: AtomicBool,
    openapi: compress::Fixed,
}

impl Inner {
    pub(crate) fn server_language(&self) -> &i18n::ServerLanguage {
        &self.server_language
    }

    /// The client candidates' posters are fetched with: the public internet
    /// only. `None` if it can't be made.
    pub(crate) fn pictures(&self) -> Option<&integrations::OutsideClient> {
        self.pictures
            .get_or_init(|| match metadata::picture_client(self.context.clone()) {
                Ok(client) => Some(client),
                Err(err) => {
                    tracing::error!("the client for pictures can't be made: {err}");
                    None
                }
            })
            .as_ref()
    }
}

impl Inner {
    /// How often a remote socket checks its sign-in still holds.
    pub(crate) fn session_check(&self) -> Duration {
        self.session_check.get().copied().unwrap_or(remote::SESSION_CHECKED_EVERY)
    }

    /// How long a remote's player has to answer a command.
    pub(crate) fn answer_within(&self) -> Duration {
        self.answer_window.get().copied().unwrap_or(remote::ANSWER_WITHIN)
    }
}

impl std::ops::Deref for AppState {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

impl Api {
    pub fn new(
        context: Context,
        db: Db,
        accounts: Accounts,
        catalog: Catalog,
        connections: Connections,
        jobs: jobs::Jobs,
        auth: Arc<dyn Auth>,
    ) -> Self {
        let hub = Hub::new(context.clone());
        let search = catalog::Search::new(catalog.clone(), jobs.cpu().clone());
        let seer =
            limits::Seer::new(limits::ProfileLimits::new(context.clone(), db.clone()), Arc::new(accounts.clone()));
        let state = AppState(Arc::new(Inner {
            notifier_changes: Default::default(),
            mail: smtp::Mail::new(context.clone(), connections.clone()),
            context,
            db,
            hub,
            targets: targets::Targets::new(),
            session_check: OnceLock::new(),
            answer_window: OnceLock::new(),
            auth,
            accounts,
            seer,
            catalog,
            search,
            connections,
            hooks: OnceLock::new(),
            listening: OnceLock::new(),
            automation: OnceLock::new(),
            gzips: compress::Gzips::new(jobs.cpu().threads()),
            jobs,
            commit: OnceLock::new(),
            blobs: OnceLock::new(),
            fetcher: OnceLock::new(),
            playback: OnceLock::new(),
            machine: OnceLock::new(),
            disk_looks: server_numbers::DiskLooks::default(),
            previews: OnceLock::new(),
            downloads: OnceLock::new(),
            push: OnceLock::new(),
            logs: OnceLock::new(),
            casting: OnceLock::new(),
            places: OnceLock::new(),
            live: OnceLock::new(),
            tuning: OnceLock::new(),
            recordings: OnceLock::new(),
            scans: OnceLock::new(),
            pictures: OnceLock::new(),
            front: OnceLock::new(),
            proxies: OnceLock::new(),
            sent_to: playback::SentTo::default(),
            tailscale: OnceLock::new(),
            peer_paths: tailscale::PeerPaths::default(),
            away: OnceLock::new(),
            discovery: OnceLock::new(),
            backups: OnceLock::new(),
            moving_in: OnceLock::new(),
            restart: OnceLock::new(),
            receiving: tokio::sync::Mutex::new(()),
            appearance_order: tokio::sync::Mutex::new(ChoiceOrders::default()),
            server_language: i18n::ServerLanguage::new(),
            stopping: watch::Sender::new(false),
            stop_called: AtomicBool::new(false),
            openapi: compress::Fixed::new(openapi_json),
        }));
        Self { state }
    }

    /// Says the server was built from `commit`, in `GET /server`; without
    /// it, or with `None` (a build that didn't know), it isn't said.
    pub fn with_commit(self, commit: Option<&'static str>) -> Self {
        if let Some(commit) = commit {
            let _ = self.state.commit.set(commit);
        }
        self
    }

    /// Takes Radarr's and Sonarr's webhooks into `hooks`, and makes their
    /// keys there: without it, no webhook is taken.
    pub fn with_hooks(self, hooks: ::automation::Hooks) -> Self {
        let _ = self.state.hooks.set(hooks);
        self
    }

    /// Where the server listens: a webhook's address is the server's own
    /// on the way to Radarr or Sonarr, on this port. Without it, only the
    /// address's path is given.
    pub fn with_listening(self, listening: std::net::SocketAddr) -> Self {
        let _ = self.state.listening.set(listening);
        self
    }

    /// Takes requests, sent through `automation`, and publishes its wants'
    /// changes as `want_changed` events: without it, a request answers 503.
    pub fn with_automation(self, automation: ::automation::Automation) -> Self {
        tokio::spawn(requests::send_changes(automation.changes(), self.state.hub.clone()));
        let _ = self.state.automation.set(automation);
        self
    }

    /// Serves pictures from `blobs`; without it, none are.
    pub fn with_blobs(self, blobs: metadata::Blobs) -> Self {
        let _ = self.state.blobs.set(blobs);
        self
    }

    /// Fetches pictures an administrator looks at to choose with
    /// `fetcher`: without it, those not fetched yet aren't shown.
    pub fn with_fetcher(self, fetcher: Arc<metadata::Fetcher>) -> Self {
        let _ = self.state.fetcher.set(fetcher);
        self
    }

    /// Plays works through `playback`: without it, playing answers
    /// `unavailable`.
    pub fn with_playback(self, playback: playback::Playback) -> Self {
        // Each session starting reads its profile's limits again, whichever
        // API it starts through (accounts.md#limits).
        playback.set_limits(Arc::new(profile_limits::LimitsNow(self.state.seer.clone())));
        // Autoplay is each profile's own setting (playback.md#autoplay), and
        // a queue's change is its targets' change, for remotes' bars.
        playback.set_autoplay(Arc::new(queue::Autoplay(self.state.accounts.clone())));
        let targets = self.state.targets.clone();
        playback.set_queue_listener(Arc::new(move |session| targets.session_changed(session)));
        if let Some(tuning) = self.state.tuning.get() {
            playback.set_other_streams(Arc::new(tuning.clone()));
            tuning.set_plays(Arc::new(playback.clone()));
        }
        // Set once, as the API is made.
        let _ = self.state.playback.set(playback);
        self
    }

    /// Makes seek previews in the background through `previews`, gives
    /// them in the play answer, and offers Settings' Background work:
    /// without it, Background work answers `unavailable`.
    pub fn with_previews(self, previews: Arc<playback::Previews>) -> Self {
        // Set once, as the API is made.
        let _ = self.state.previews.set(previews);
        self
    }

    /// Converted downloads and their queue (playback.md#converted-downloads):
    /// without them, their routes answer `unavailable`.
    pub fn with_downloads(self, downloads: playback::Downloads) -> Self {
        // Set once, as the API is made.
        let _ = self.state.downloads.set(downloads);
        self
    }

    /// Tells each profile of its downloads that changed
    /// (`conversion_changed`), and the profiles that manage its account's
    /// downloads, and the administrators who see it in Activity
    /// (`activity_downloads`), until the server stops.
    pub async fn send_download_changes(self) {
        let Some(downloads) = self.state.downloads.get().cloned() else { return };
        let mut changes = downloads.changes();
        // Who manages each profile's downloads, read again on any change but
        // progress, and at least every MANAGERS_KEPT: progress comes often.
        let mut managers: HashMap<Uuid, (i64, Vec<Uuid>)> = HashMap::new();
        while let Some(changed) = changes.recv().await {
            self.state.hub.publish(events::Event::conversion_changed(&changed, changed.profile));
            let audience = activity::audience_of(&self.state.accounts, changed.profile).await;
            if let Some(events::Audience::Activity { account, .. }) = &audience {
                let now = self.state.context.now_ms();
                let kept = managers.get(&changed.profile).filter(|(read, _)| {
                    changed.progress && now.saturating_sub(*read) < MANAGERS_KEPT.as_millis() as i64
                });
                if kept.is_none() {
                    let read = downloads::managers_of(&self.state, *account, changed.profile).await;
                    managers.insert(changed.profile, (now, read));
                }
                for manager in managers.get(&changed.profile).map(|(_, them)| them.as_slice()).unwrap_or_default() {
                    self.state.hub.publish(events::Event::conversion_changed(&changed, *manager));
                }
            }
            if let Some(audience) = audience {
                self.state.hub.publish(events::Event::activity_downloads(&changed, audience));
            }
        }
    }

    /// Tells sessions playing a file of its previews made a moment ago
    /// (`previews_ready`), until the server stops.
    pub async fn send_previews_ready(self) {
        let Some(previews) = self.state.previews.get().cloned() else { return };
        let mut made = previews.made();
        loop {
            match made.recv().await {
                Ok(files) => self.previews_ready(&files).await,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    }

    async fn previews_ready(&self, files: &[uuid::Uuid]) {
        let Some(playback) = self.state.playback.get() else { return };
        for (session, profile, key) in playback.sessions_playing(files) {
            if let Some(set) = playback.previews_at(&key).await {
                let answer = background::previews_answer(play::STREAMS, &key, &set);
                self.state.hub.publish(events::Event::previews_ready(profile, session, &answer));
            }
        }
    }

    /// Reads the server's numbers from `machine`, for Activity: without it,
    /// they answer `unavailable`.
    /// Reads the logs in `data_dir` for Settings → Logs, and raises their
    /// levels through `levels`: without it, the logs' routes answer
    /// `unavailable`.
    pub fn with_logs(self, data_dir: std::path::PathBuf, levels: logs::Levels) -> Self {
        // Set once, as the API is made.
        let _ = self.state.logs.set(server_logs::LogsState { data_dir, levels, counted: Default::default() });
        self
    }

    pub fn with_machine(self, machine: playback::Machine) -> Self {
        // Set once, as the API is made.
        let _ = self.state.machine.set(machine);
        self
    }

    /// Casts to the network's devices through `casting`: without it,
    /// casting answers `unavailable`.
    pub fn with_casting(self, casting: cast::Casting) -> Self {
        // Its devices are the device menu's targets too.
        casting.serve_targets(self.state.targets.clone());
        // Set once, as the API is made.
        let _ = self.state.casting.set(casting);
        self
    }

    /// Live TV through `live`: without it, its routes answer
    /// `unavailable`.
    pub fn with_live(self, live: live::Live) -> Self {
        // Set once, as the API is made.
        let _ = self.state.live.set(live);
        self
    }

    /// Watching channels through `tuning`: without it, watching answers
    /// `unavailable`.
    pub fn with_tuning(self, tuning: live::tuning::Tuning) -> Self {
        // A profile whose Live TV or groups are taken away stops watching,
        // whether or not its player reports (accounts.md#limits).
        tuning.set_allowed(Arc::new(live_tv::LiveAllowed(self.state.seer.clone())));
        // Its channels count with its plays against its streams.
        if let Some(playback) = self.state.playback.get() {
            playback.set_other_streams(Arc::new(tuning.clone()));
            tuning.set_plays(Arc::new(playback.clone()));
        }
        // Set once, as the API is made.
        let _ = self.state.tuning.set(tuning);
        self
    }

    /// Live TV's recordings through `recordings`: without it, their routes
    /// answer `unavailable`.
    pub fn with_recordings(self, recordings: live::recordings::Recordings) -> Self {
        // Set once, as the API is made.
        let _ = self.state.recordings.set(recordings);
        self
    }

    /// Scans' progress from `scanner`, and how each location finds changes
    /// from `watcher` (scanning.md#progress).
    pub fn with_scans(self, scanner: Arc<scan::Scanner>, watcher: Arc<scan::watch::Watcher>) -> Self {
        let _ = self.state.scans.set((scanner, watcher));
        self
    }

    /// Places for addresses (ops.md#places-for-addresses): answers carry
    /// each address's place, and Settings → Network turns the list on.
    pub fn with_places(self, places: ::places::Places) -> Self {
        let _ = self.state.places.set(places);
        self
    }

    /// Makes and restores backups with `backups`; a restore asks the
    /// program to restart by sending `true` on `restart`. Without it,
    /// backups' routes answer `unavailable`.
    pub fn with_backups(self, backups: ::backups::Backups, restart: watch::Sender<bool>) -> Self {
        let _ = self.state.backups.set(backups);
        let _ = self.state.restart.set(restart);
        self
    }

    /// Moves in from Plex with `moving_in`. Without it, moving in's routes
    /// answer `unavailable`.
    pub fn with_moving_in(self, moving_in: ::moving_in::MovingIn) -> Self {
        let _ = self.state.moving_in.set(moving_in);
        self
    }

    /// Puts `front` in front of the API: it's given the API's router and
    /// gives back the one that's served (the Jellyfin-compatible API, which
    /// answers its own requests and passes the rest on).
    pub fn with_front(self, front: Front) -> Self {
        // Set once, as the API is made.
        let _ = self.state.front.set(front);
        self
    }

    /// Believes the forwarded headers of the proxies in `trusted`, and of
    /// no one else, for who each request is from
    /// ([remote.md](../../../specs/remote.md#setting-it-up)).
    pub fn with_trusted_proxies(self, trusted: proxies::Trusted) -> Self {
        let context = self.state.context.clone();
        self.with_proxies(proxies::Proxies::configured(context, trusted, proxies::SetBy::File))
    }

    /// Believes the forwarded headers of the proxies `proxies` names at
    /// each request: the configuration's, or the list Settings → Network
    /// keeps.
    pub fn with_proxies(self, proxies: proxies::Proxies) -> Self {
        let _ = self.state.proxies.set(proxies);
        self
    }

    /// Bosh's address and its checks (remote.md#one-address): without it,
    /// Settings → Network → Address and the checks answer `unavailable`.
    pub fn with_away(self, away: Option<::away::Away>) -> Self {
        if let Some(away) = away {
            let _ = self.state.away.set(away);
        }
        self
    }

    /// Signs browsers on the tailnet in as their Tailscale user, asking
    /// `local_api` who they are, once the owner turns it on
    /// (accounts.md#tailscale).
    pub fn with_tailscale(self, local_api: ::tailscale::LocalApi) -> Self {
        let _ = self.state.tailscale.set(local_api);
        self
    }

    /// Shows in Settings → Other apps whether the server answers Jellyfin
    /// apps looking for servers, as `of` says (jellyfin.md#discovery).
    pub fn with_discovery(self, of: DiscoveryStateOf) -> Self {
        let _ = self.state.discovery.set(of);
        self
    }

    /// Checks remote sockets' sign-ins every `every` rather than every
    /// [`remote::SESSION_CHECKED_EVERY`]: for tests.
    pub fn with_session_check(self, every: Duration) -> Self {
        let _ = self.state.session_check.set(every);
        self
    }

    /// Gives remote players `within` to answer a command rather than five
    /// seconds: for tests.
    pub fn with_answer_window(self, within: Duration) -> Self {
        let _ = self.state.answer_window.set(within);
        self
    }

    /// What remotes play on and control: where cast sessions register as
    /// targets.
    pub fn targets(&self) -> &targets::Targets {
        &self.state.targets
    }

    /// The server's language once read, for what else writes words (the
    /// Jellyfin-compatible API): the API's own, so when Settings → Server
    /// changes it, both read it again. It's made with the API and nowhere
    /// else, so there's never a second one to fall out of step.
    pub fn server_language(&self) -> i18n::ServerLanguage {
        self.state.server_language.clone()
    }

    /// Ends the sessions playing what their profile's limits no longer let
    /// through: for changes to works' ratings made outside the API (a
    /// match, a refresh, a scan) in `libraries`, as the API does for its
    /// own (accounts.md#limits). Only plays of works in those libraries
    /// read their limits again for them.
    pub async fn end_what_isnt_seen_in(&self, libraries: &[Uuid]) {
        let changing = profile_limits::changing(&self.state, playback::LimitsChange::Libraries(libraries.to_vec()));
        profile_limits::end_what_isnt_seen(&self.state, changing).await;
    }

    /// What each profile may see and play, for the server's other parts
    /// (the Jellyfin-compatible API, playback's callers, casting).
    pub fn seer(&self) -> &limits::Seer {
        &self.state.seer
    }

    /// Publishes playback's changes as Activity's events, each to those who
    /// see the session, until `changes` ends: run beside the server.
    pub fn send_activity(
        &self,
        changes: tokio::sync::broadcast::Receiver<playback::LiveChange>,
    ) -> impl Future<Output = ()> + Send + 'static {
        activity::send_changes(changes, self.state.accounts.clone(), self.state.hub.clone())
    }

    /// Publishes Live TV's sessions ending as events to their profiles
    /// (taken over, stopped, offline), until `endings` ends: run beside
    /// the server.
    pub fn send_live_endings(
        &self,
        endings: tokio::sync::broadcast::Receiver<live::tuning::Ending>,
    ) -> impl Future<Output = ()> + Send + 'static {
        live_watch::send_endings(endings, self.state.hub.clone())
    }

    /// Publishes channel casts that stopped as events to their casters
    /// (taken over, off air, the device lost), while the server casts: run
    /// beside the server.
    pub fn send_cast_stops(&self) -> impl Future<Output = ()> + Send + 'static {
        let stopped = self.state.casting.get().map(cast::Casting::channels_stopped);
        let hub = self.state.hub.clone();
        async move {
            if let Some(stopped) = stopped {
                casting::send_stops(stopped, hub).await;
            }
        }
    }

    /// Tells those who see a library each time a scan of one of its
    /// locations is queued or leaves the queue (`scan_queued`), so a page
    /// showing a scan queued needn't ask again on a timer: run beside the
    /// server.
    pub fn send_scans_queued(&self) -> impl Future<Output = ()> + Send + 'static {
        libraries::send_scans_queued(self.state.jobs.changes(scan::SCAN_LOCATION), self.state.clone())
    }

    /// Publishes recordings' and schedules' changes as events, until
    /// `changes` ends: run beside the server.
    pub fn send_recording_changes(
        &self,
        changes: tokio::sync::broadcast::Receiver<live::recordings::RecordingChange>,
    ) -> impl Future<Output = ()> + Send + 'static {
        live_recordings::send_changes(changes, self.state.hub.clone())
    }

    /// Where the server's parts publish events.
    pub fn hub(&self) -> &Hub {
        &self.state.hub
    }

    /// Every route, with what every answer gets.
    pub fn router(&self) -> Router {
        let (router, document) = routes().split_for_parts();
        let router = layers::around(router, &document, self.state.clone())
            .layer(DefaultBodyLimit::max(BODY_LIMIT))
            .with_state(self.state.clone());
        let router = match self.state.front.get() {
            Some(front) => front(router),
            None => router,
        };
        // Around everything, the Jellyfin-compatible API's too: what each
        // answer sends, and to whom, for Activity.
        let router = layers::counted(router, self.state.clone());
        // Outside that, as what's sent counts as home or away by it: which
        // tailnet devices are at home.
        let recognize = axum::middleware::from_fn_with_state(self.state.clone(), tailscale::recognize_home);
        let router = router.layer(recognize);
        // And who reaches Bosh's address the long way (remote.md#from-home).
        let router = router.layer(axum::middleware::from_fn_with_state(self.state.clone(), address::note_arrivals));
        // And where pages on HTTPS come from, for the owner's password at home.
        let router = router.layer(axum::middleware::from_fn_with_state(self.state.clone(), two_step::note_https));
        // Outside that: who each request is from, as every route reads it.
        let proxies = self.state.proxies.get().cloned().unwrap_or_default();
        proxies::layer(router, proxies)
    }

    /// Serves the API on `listener` until [`Api::stop`]; requests already
    /// running then finish.
    pub fn serve(&self, listener: TcpListener) -> impl Future<Output = io::Result<()>> + Send + 'static {
        let mut stopping = self.state.stopping.subscribe();
        // Search's index of slips is built in the background from the
        // start, and again from the catalog's changes; until it's ready,
        // words are found as typed.
        tokio::spawn(keep_search(self.state.search.clone(), self.state.stopping.subscribe()));
        let accounts = self.state.accounts.clone();
        let proxies = self.state.proxies.get().cloned();
        let mut stop = stopping.clone();
        tokio::spawn(async move {
            let mut minute = tokio::time::interval(Duration::from_secs(60));
            loop {
                tokio::select! {
                    _ = minute.tick() => {
                        if let Err(err) = accounts.forget_expired_recipients().await {
                            tracing::warn!("could not clear expired invitation recipients: {err}");
                        }
                        if let Some(proxies) = &proxies {
                            proxies.keep_https().await;
                        }
                    }
                    _ = stop.changed() => return,
                }
            }
        });
        // Each request knows the address it came from, for the sign-in
        // limits (behind a named proxy, the client's: `proxies`).
        // A named proxy's connections are its clients', so they aren't
        // capped as one network's (ops.md#connections).
        let state = self.state.clone();
        let peer_is = move |ip| {
            if state.proxies.get().is_some_and(|proxies| proxies.trusted().contains(ip)) {
                serving::Peer::NamedProxy
            } else if places::home(&state).is_own(ip) {
                // The server's own address: from this computer.
                serving::Peer::Home
            } else {
                serving::Peer::by_address(ip)
            }
        };
        serving::serve(
            listener,
            self.router(),
            async move {
                // Ends on the stop, or if the API is gone.
                let _ = stopping.wait_for(|&stop| stop).await;
            },
            peer_is,
        )
    }

    /// Stops taking requests: `/health/ready` and the API answer `503`,
    /// clients are told by `server_stopping`, and event streams end.
    pub fn stop(&self) {
        if self.state.stop_called.swap(true, Ordering::SeqCst) {
            return;
        }
        // Published before streams are told to end, so they send it.
        self.state.hub.publish(Event::new(EventType::ServerStopping, Audience::Everyone, serde_json::Map::new()));
        self.state.stopping.send_replace(true);
    }
}

/// How often search is asked whether its index of slips is due: it builds
/// at most every [`catalog::BUILD_EVERY`] itself, so this only has to be
/// often enough that a due build isn't a tick late.
const SEARCH_ASKED_EVERY: Duration = Duration::from_secs(1);

/// Builds search's index of slips now, then again from the catalog's
/// changes, at most every [`catalog::BUILD_EVERY`], until the stop.
async fn keep_search(search: catalog::Search, mut stopping: watch::Receiver<bool>) {
    let mut every = tokio::time::interval(SEARCH_ASKED_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = every.tick() => search.refresh(),
            _ = stopping.wait_for(|&stop| stop) => return,
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Bosh",
        description = "The Bosh media server's own API. Conventions: specs/api.md.",
        license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only"),
    ),
    tags(
        (name = "server", description = "The server itself: health, what it is, this document"),
        (name = "events", description = "The event stream"),
        (name = "auth", description = "Setting up, signing in and out, who is signed in, switching profile, confirming for administration, and accepting invitations"),
        (name = "account", description = "The account's own pages, and its profiles"),
        (name = "users", description = "Administrators' accounts, roles and invitations"),
        (name = "libraries", description = "Libraries, and the folders to make them from"),
        (name = "collections", description = "Libraries' collections, smart rules, and the rows on Home and libraries' homes"),
        (name = "playlists", description = "The profile's own playlists"),
        (name = "connections", description = "Connections to what's outside the server"),
        (name = "automation", description = "Automation: requests, wants, and Radarr's and Sonarr's webhooks"),
        (name = "playback", description = "Playing works: decisions, sessions and their streams"),
        (name = "remote", description = "Remote control: the account's players, and commands to them"),
        (name = "household", description = "Profiles' limits, labels on works, and what a profile sees"),
        (name = "cast", description = "Casting to the network's Google Cast and AirPlay devices, and Settings → Network"),
        (name = "live", description = "Live TV: providers, the lineup, groups and guides for administrators; channels, groups, the guide and favorites for profiles"),
        (name = "activity", description = "Activity, for administrators: the play sessions now and stopping one, the job queue, the server's numbers, the dashboard and History"),
        (name = "notifications", description = "Profile history, delivery preferences and web push"),
        (name = "moving_in", description = "Moving in from Plex, for administrators: signing in with Plex, the plan, the move, its progress and report"),
    ),
    components(schemas(ErrorCode, EventType, remote::RemoteIn, remote::RemoteOut)),
)]
struct Document;

// The API's routes, in groups of functions of their own: one function
// chaining them all made a stack frame, in a debug build, past Windows'
// 1 MiB main thread (each `routes!` keeps its temporaries on it).
/// The server, setup and signing in, Quick Connect's approval among them.
fn the_server_and_signing_in() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(server))
        .routes(routes!(artwork::sign_in_art))
        .routes(routes!(settings::get_server, settings::change_server))
        .routes(routes!(settings::get_playback, settings::change_playback))
        .routes(routes!(openapi))
        .routes(routes!(auth::setup_state, auth::setup))
        .routes(routes!(setup::check_code))
        .routes(routes!(setup::get_progress, setup::set_progress))
        .routes(routes!(gate::keys_state, gate::unlock))
        .routes(routes!(auth::sign_in))
        .routes(routes!(two_step::sign_in_options))
        .routes(routes!(two_step::asked, two_step::take))
        .routes(routes!(two_step::passkey_challenge))
        .routes(routes!(passkeys::sign_in_challenge))
        .routes(routes!(passkeys::sign_in))
        .routes(routes!(auth::sign_out))
        .routes(routes!(auth::me))
        .routes(routes!(auth::confirm))
        .routes(routes!(auth::switch))
        .routes(routes!(sso::ways))
        .routes(routes!(sso::start_sign_in, sso::start))
        .routes(routes!(sso::callback))
        .routes(routes!(sso::joining, sso::join))
        .routes(routes!(sso::tried))
        .routes(routes!(tailscale::device_view))
        .routes(routes!(tailscale::sign_in))
        .routes(routes!(quick_connect::look_up))
        .routes(routes!(quick_connect::approve))
        .routes(routes!(quick_connect::undo))
        .routes(routes!(quick_connect::get_settings, quick_connect::change_settings))
}

/// Invitations, accounts, profiles and sessions.
fn people() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(invitations::preview))
        .routes(routes!(invitations::accept))
        .routes(routes!(invitations::prefill))
        .routes(routes!(invitations::retry))
        .routes(routes!(invitations::list, invitations::make))
        .routes(routes!(invitations::withdraw))
        .routes(routes!(household::own_account))
        .routes(routes!(email::get, email::change))
        .routes(routes!(email::verify))
        .routes(routes!(household::own_profiles, household::add_own_profile))
        .routes(routes!(household::own_sessions))
        .routes(routes!(household::end_own_session))
        .routes(routes!(household::own_sign_out_everywhere))
        .routes(routes!(household::change_password))
        .routes(routes!(two_step::own))
        .routes(routes!(two_step::begin_app, two_step::finish_app))
        .routes(routes!(two_step::new_recovery_codes))
        .routes(routes!(two_step::due_recovery_codes))
        .routes(routes!(passkeys::own, passkeys::add))
        .routes(routes!(passkeys::own_challenge))
        .routes(routes!(passkeys::begin_adding))
        .routes(routes!(passkeys::rename, passkeys::remove))
        .routes(routes!(passkeys::turn_on))
        .routes(routes!(two_step::turn_off_own))
        .routes(routes!(two_step::turn_off))
        .routes(routes!(two_step::settings, two_step::change_settings))
        .routes(routes!(sso::own_sign_in))
        .routes(routes!(sso::unlink_own))
        .routes(routes!(tailscale::link))
        .routes(routes!(sso::account_links))
        .routes(routes!(sso::unlink_account))
        .routes(routes!(sso::get_provider, sso::save_provider, sso::change_provider, sso::remove_provider))
        .routes(routes!(sso::check_provider))
        .routes(routes!(tailscale::settings, tailscale::change))
        .routes(routes!(household::get_profile, household::change_profile, household::delete_profile))
        .routes(routes!(household::set_role))
        .routes(routes!(household::get_libraries, household::set_libraries))
        .routes(routes!(household::set_hidden_libraries))
        .routes(routes!(household::set_pin, household::remove_pin))
        .routes(routes!(household::get_picture, household::set_picture, household::remove_picture))
        .routes(routes!(household::hand_over))
        .routes(routes!(household::list_accounts, household::make_account))
        .routes(routes!(household::get_account, household::change_account, household::delete_account))
        .routes(routes!(household::set_account_password))
        .routes(routes!(household::add_profile))
        .routes(routes!(household::account_sessions))
        .routes(routes!(household::end_account_session))
        .routes(routes!(household::account_sign_out_everywhere))
}

/// Apps and devices: Jellyfin apps and app passwords.
fn apps_and_devices() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(apps::list))
        .routes(routes!(apps::end_jellyfin_app))
        .routes(routes!(apps::make))
        .routes(routes!(apps::end))
        .routes(routes!(downloads::ask, downloads::list))
        .routes(routes!(downloads::usual_subtitles))
        .routes(routes!(downloads::cancel))
        .routes(routes!(downloads::ask_again))
        .routes(routes!(downloads::devices))
        .routes(routes!(downloads::device, downloads::set_device, downloads::change_device, downloads::remove_device))
        .routes(routes!(downloads::check_in))
        .routes(routes!(downloads::report))
        .routes(routes!(downloads::played))
        .routes(routes!(notices::list))
        .routes(routes!(notices::updates, notices::set_updates))
        .routes(routes!(notices::mark))
        .routes(routes!(notices::settings, notices::save))
        .routes(routes!(notices::test))
        .routes(routes!(notices::services::personal, notices::services::destination))
        .routes(routes!(notices::services::admin, notices::services::configure, notices::services::shared))
        .routes(routes!(push::get, push::subscribe, push::unsubscribe))
}

/// Libraries, their works, matching and search.
fn libraries_and_works() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(libraries::list, libraries::add))
        .routes(routes!(libraries::get, libraries::change, libraries::remove))
        .routes(routes!(libraries::shared_order, libraries::order))
        .routes(routes!(libraries::add_location))
        .routes(routes!(libraries::remove_location))
        .routes(routes!(libraries::folders))
        .routes(routes!(background::get))
        .routes(routes!(background::set_hours))
        .routes(routes!(background::make_now, background::back_to_quiet_hours))
        .routes(routes!(background::failed))
        .routes(routes!(background::retry))
        .routes(routes!(background::remove))
        .routes(routes!(background::work))
        .routes(routes!(libraries::scan, libraries::scan_status))
        .routes(routes!(libraries::scan_location))
        .routes(routes!(libraries::forget_location))
        .routes(routes!(libraries::forget_missing))
        .routes(routes!(needs_match::list))
        .routes(routes!(needs_match::own))
        .routes(routes!(needs_match::close_calls))
        .routes(routes!(needs_match::close_call_right))
        .routes(routes!(needs_match::close_call_match))
        .routes(routes!(problems::list))
        .routes(routes!(problems::retry))
        .routes(routes!(libraries::works))
        .routes(routes!(libraries::letters))
        .routes(routes!(libraries::genres))
        .routes(routes!(artwork::get, manage::choose_artwork))
        .routes(routes!(manage::artwork, manage::choose_artworks))
        .routes(routes!(manage::artwork_option))
        .routes(routes!(works::home))
        .routes(routes!(works::get))
        .routes(routes!(watched::mark))
        .routes(routes!(watched::hide))
        .routes(routes!(follows::follow))
        .routes(routes!(my_list::set_listed))
        .routes(routes!(my_list::rate))
        .routes(routes!(my_list::list))
        .routes(routes!(related::list))
        .routes(routes!(manage::get_fields, manage::change_fields))
        .routes(routes!(manage::match_work))
        .routes(routes!(manage::scan))
        .routes(routes!(manage::unplayable))
        .routes(routes!(manage::forget))
        .routes(routes!(manage::candidates))
        .routes(routes!(manage::candidate_poster))
        .routes(routes!(people::get))
        .routes(routes!(people::photo))
        .routes(routes!(search::search))
        .routes(routes!(not_here::search))
        .routes(routes!(not_here::get))
        .routes(routes!(not_here::poster))
        .routes(routes!(not_here::set_listed))
}

/// Collections, rules' counts and pinned rows; the
/// profile's playlists (catalog.md#collections-and-playlists).
fn collections_and_playlists() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(collections::list, collections::add))
        .routes(routes!(collections::get, collections::change, collections::remove))
        .routes(routes!(collections::uses))
        .routes(routes!(collections::artwork))
        .routes(routes!(collections::artwork_choices, collections::choose_artwork))
        .routes(routes!(pictures::add_from_link))
        .routes(routes!(pictures::get))
        .routes(routes!(pictures::cover))
        .merge(
            OpenApiRouter::new().routes(routes!(pictures::add)).layer(DefaultBodyLimit::max(pictures::UPLOAD_AT_MOST)),
        )
        .routes(routes!(collections::works, collections::add_works))
        .routes(routes!(collections::remove_work))
        .routes(routes!(collections::move_work))
        .routes(routes!(collections::of_work))
        .routes(routes!(collections::count))
        .routes(routes!(collections::home_rows, collections::set_home_rows))
        .routes(routes!(collections::library_rows, collections::set_library_rows))
        .routes(routes!(works::library_home))
        .routes(routes!(box_sets::list))
        .routes(routes!(box_sets::get, box_sets::change))
        .routes(routes!(box_sets::of_work))
        .routes(routes!(box_sets::artwork_choices))
        .routes(routes!(box_sets::poster))
        .routes(routes!(box_sets::artwork))
        .routes(routes!(playlists::list, playlists::add))
        .routes(routes!(playlists::get, playlists::change, playlists::remove))
        .routes(routes!(playlists::entries, playlists::add_entries))
        .routes(routes!(playlists::remove_entry))
        .routes(routes!(playlists::move_entry))
        .routes(routes!(playlists::of_work))
        .routes(routes!(playlists::save_queue))
}

/// A show's page: the show and its seasons' episodes, and marking a season or the show.
fn shows() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(shows::get))
        .routes(routes!(shows::season))
        .routes(routes!(show_marks::mark_show))
        .routes(routes!(show_marks::mark_season))
}

/// Limits, connections, backups, casting and the network.
fn limits_and_settings() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(profile_limits::get_limits, profile_limits::set_limits))
        .routes(routes!(profile_limits::sees))
        .routes(routes!(profile_limits::check))
        .routes(routes!(profile_limits::labels))
        .routes(routes!(profile_limits::set_work_labels))
        .routes(routes!(profile_limits::ratings))
        .routes(routes!(connections::list, connections::add))
        .routes(routes!(connections::change, connections::remove))
        .routes(routes!(connections::integrations))
        .routes(routes!(automation::get_webhook, automation::renew_webhook))
        .routes(routes!(automation::choices))
        .routes(routes!(automation::receive))
        .routes(routes!(requests::list, requests::request))
        .routes(routes!(requests::remove))
        .routes(routes!(requests::options))
        .routes(routes!(requests_rows::rows))
        .routes(routes!(requests_rows::list))
        .routes(routes!(requests::wanted))
        .routes(routes!(requests::get_import_target, requests::set_import_target, requests::clear_import_target))
        .routes(routes!(play::report))
        .routes(routes!(play::read_ahead))
        .routes(routes!(backups::list, backups::back_up_now))
        .routes(routes!(backups::change))
        .routes(routes!(casting::devices))
        .routes(routes!(casting::show_pin))
        .routes(routes!(casting::pair))
        .routes(routes!(network::get_settings, network::change_settings))
        .routes(routes!(network::list_devices, network::add_device))
        .routes(routes!(network::forget_device))
        .routes(routes!(network::list_pairings))
        .routes(routes!(network::forget_pairing))
        .routes(routes!(trusted_proxies::get_proxies, trusted_proxies::add_proxies, trusted_proxies::remove_proxy))
        .routes(routes!(address::offer_address))
        .routes(routes!(address::get_address, address::set_address))
        .routes(routes!(address::start_away_check, address::cancel_away_check))
        .routes(routes!(address::show_again))
        .routes(routes!(address::tell_away_check))
        .routes(routes!(address::start_home_check))
        .routes(routes!(address::finish_home_check))
        .routes(routes!(away_check::start))
        .routes(routes!(away_check::download))
        .routes(routes!(away_check::report))
        .routes(routes!(places::get_places, places::change_places))
        .routes(routes!(places::update_places))
}

/// A Schedules Direct connection's own screens: its account, finding and
/// choosing lineups, and their stations.
#[cfg(feature = "schedulesdirect")]
fn schedules_direct() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(schedules_direct::account))
        .routes(routes!(schedules_direct::countries))
        .routes(routes!(schedules_direct::headends))
        .routes(routes!(schedules_direct::add_lineup, schedules_direct::remove_lineup))
        .routes(routes!(schedules_direct::stations))
}

#[cfg(not(feature = "schedulesdirect"))]
fn schedules_direct() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
}

/// Activity's numbers and History, and how long History is kept.
fn activity_numbers_and_history() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(server_numbers::server))
        .routes(routes!(server_logs::page))
        .routes(routes!(server_logs::request))
        .routes(routes!(server_logs::get_levels, server_logs::raise, server_logs::lower))
        .routes(routes!(server_numbers::dashboard))
        .routes(routes!(history::list))
        .routes(routes!(history::get_kept, history::set_kept))
        .routes(routes!(history::kept_out))
}

/// Administrators' Activity: its sessions, the queue of converted
/// downloads, and the job queue.
fn activity() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(activity::sessions))
        .routes(routes!(activity::sessions_count))
        .routes(routes!(activity::sending))
        .routes(routes!(activity::downloads))
        .routes(routes!(activity::downloads_count))
        .routes(routes!(activity::stop))
        .routes(routes!(tasks::list))
        .routes(routes!(tasks::pause))
        .routes(routes!(tasks::resume))
        .routes(routes!(tasks::run_now))
        .routes(routes!(tasks::cancel))
        .routes(routes!(task_runs::kinds))
        .routes(routes!(task_runs::runs))
        .routes(routes!(task_runs::items))
        .routes(routes!(task_runs::retry))
        .routes(routes!(task_runs::stats))
        .routes(routes!(task_runs::busy))
}

/// A session's queue (playback.md#the-queue).
fn the_queue() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(queue::get, queue::add, queue::clear))
        .routes(routes!(queue::shuffle))
        .routes(routes!(queue::move_entry))
        .routes(routes!(queue::remove))
}

/// Live TV for administrators: providers, the lineup editor, groups,
/// guides and settings.
fn live_tv_settings() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(live_tv::list_providers, live_tv::add_provider))
        .routes(routes!(live_tv::test_provider))
        .routes(routes!(live_tv::change_provider, live_tv::remove_provider))
        .routes(routes!(live_tv::order_providers))
        .routes(routes!(live_tv::refresh_provider))
        .routes(routes!(live_tv::get_choice, live_tv::set_choice))
        .routes(routes!(live_tv::discover))
        .routes(routes!(live_tv::lineup))
        .routes(routes!(live_tv::bulk))
        .routes(routes!(live_tv::merge))
        .routes(routes!(live_tv::split))
        .routes(routes!(live_tv::keep_apart))
        .routes(routes!(live_tv::change_channel))
        .routes(routes!(live_tv::release))
}

/// Live TV's groups, guides and settings, for administrators.
fn live_tv_groups_and_guides() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(live_tv::admin_groups))
        .routes(routes!(live_tv::change_group))
        .routes(routes!(live_tv::merge_groups))
        .routes(routes!(live_tv::change_groups))
        .routes(routes!(live_tv::order_groups))
        .routes(routes!(live_tv::guides))
        .routes(routes!(live_tv::order_guides))
        .routes(routes!(live_tv::refresh_guide))
        .routes(routes!(live_tv::refresh_guides))
        .routes(routes!(live_tv::get_settings, live_tv::set_settings))
}

/// Live TV for profiles: their groups, channels, guide, favorites, pins
/// and logos.
fn live_tv_watching() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(live_tv::groups))
        .routes(routes!(live_tv::channels))
        .routes(routes!(live_tv::place))
        .routes(routes!(live_tv::guide))
        .routes(routes!(live_tv::start))
        .routes(routes!(live_tv::add_favorite, live_tv::remove_favorite))
        .routes(routes!(live_tv::set_pins))
        .routes(routes!(live_tv::logo))
}

/// Live TV's recordings: rules, the schedule, and what was recorded.
fn live_tv_recordings() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(live_recordings::list_rules, live_recordings::add_rule))
        .routes(routes!(live_recordings::get_rule, live_recordings::change_rule, live_recordings::remove_rule))
        .routes(routes!(live_recordings::schedule))
        .routes(routes!(live_recordings::list_recordings))
        .routes(routes!(live_recordings::get_recording, live_recordings::remove_recording))
        .routes(routes!(live_recordings::restore_recording))
}

/// Casting a Live TV channel, and its channel up and down: each answers
/// once the device plays, as a cast does.
fn channel_casts() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(casting::cast_channel)).routes(routes!(casting::step_channel))
}

fn live_tv_sessions() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(live_watch::get_session, live_watch::stop))
        .routes(routes!(live_watch::report))
        .routes(routes!(live_watch::smaller))
}

/// Moving in from Plex.
fn moving_in_from_plex() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(moving_in::sign_in, moving_in::sign_in_state))
        .routes(routes!(moving_in::servers))
        .routes(routes!(moving_in::choose_server))
        .routes(routes!(moving_in::plan))
        .routes(routes!(moving_in::check_folder))
        .routes(routes!(moving_in::check_pin))
        .routes(routes!(moving_in::start))
        .routes(routes!(moving_in::get, moving_in::stop))
        .routes(routes!(moving_in::report))
}

fn routes() -> OpenApiRouter<AppState> {
    let api = the_server_and_signing_in()
        .merge(activity_numbers_and_history())
        .merge(the_queue())
        .merge(people())
        .merge(apps_and_devices())
        .merge(libraries_and_works())
        .merge(collections_and_playlists())
        .merge(shows())
        .merge(limits_and_settings())
        .merge(schedules_direct())
        .merge(moving_in_from_plex())
        .merge(activity())
        .merge(live_tv_settings())
        .merge(live_tv_groups_and_guides())
        .merge(live_tv_watching())
        .merge(live_tv_sessions())
        .merge(live_tv_recordings())
        .route_layer(axum::middleware::from_fn(layers::time_limit))
        // Starting a stream waits on the transcoder's job (a remux reads
        // the file's keyframes): a longer limit, around the shorter one.
        .routes(routes!(play::play))
        // Watching a channel waits for a tuner's first bytes, and the
        // transcoder's live channel.
        .routes(routes!(live_watch::watch))
        .route_layer(axum::middleware::from_fn(layers::play_time_limit))
        // A cast answers once the device plays, up to 3 minutes.
        .routes(routes!(casting::cast))
        .merge(channel_casts())
        .route_layer(axum::middleware::from_fn(layers::cast_time_limit))
        // Uploads take as long as the file does, checking a backup reads
        // all of it, a restore checks one and backs up first, and setting
        // the passphrase waits for a backup running.
        .routes(routes!(backups::set_passphrase))
        .routes(routes!(backups::restore))
        .routes(routes!(backups::setup_restore))
        .routes(routes!(backups::upload))
        .routes(routes!(backups::setup_upload))
        .routes(routes!(backups::check))
        // Streams run for as long as the client stays.
        .routes(routes!(events::stream))
        .routes(routes!(server_logs::follow))
        .routes(routes!(remote::socket))
        .routes(routes!(play::stream))
        .routes(routes!(downloads::file))
        .routes(routes!(downloads::subtitles))
        .routes(routes!(live_watch::stream))
        .routes(routes!(casting::stream));
    OpenApiRouter::with_openapi(Document::openapi())
        .routes(routes!(live))
        .routes(routes!(ready))
        .routes(routes!(away_check::signed))
        .route_layer(axum::middleware::from_fn(layers::time_limit))
        .nest("/api/v1", api)
}

/// The OpenAPI document, as served and as committed (`openapi.json`).
pub fn openapi_json() -> String {
    let (_, mut document) = routes().split_for_parts();
    // The sockets' messages, by path: on the document rather than the
    // operation, whose extensions are written in no fixed order.
    document.extensions =
        Some(utoipa::openapi::extensions::ExtensionsBuilder::new().add("x-websockets", remote::described()).build());
    // Writing a document of plain data to a string can't fail.
    let mut json = serde_json::to_string_pretty(&document).unwrap_or_default();
    json.push('\n');
    json
}

/// The process is running.
#[utoipa::path(
    get,
    path = "/health/live",
    operation_id = "health_live",
    tag = "server",
    responses((status = 200, description = "The process runs")),
    extensions(("x-access" = json!("public"))),
)]
async fn live() -> StatusCode {
    StatusCode::OK
}

/// The server takes requests: its database is open and migrated, and it
/// isn't stopping. For Docker, the service and the Synology package; it
/// says nothing more.
#[utoipa::path(
    get,
    path = "/health/ready",
    operation_id = "health_ready",
    tag = "server",
    responses(
        (status = 200, description = "Ready"),
        (status = 503, description = "Not ready"),
    ),
    extensions(("x-access" = json!("public"))),
)]
async fn ready(State(state): State<AppState>) -> StatusCode {
    let answers = tokio::time::timeout(READY_WAIT, state.db.ping()).await.is_ok_and(|r| r.is_ok());
    if answers && !*state.stopping.borrow() { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE }
}

/// What the server is, so a client can adapt. More fields come with the
/// parts that own them: the server's id with its key, what it offers with
/// the features that can be off.
#[derive(Serialize, ToSchema)]
struct ServerInfo {
    /// The server's name, once setup or Settings names it.
    name: Option<String>,
    /// The server's BCP 47 language (Settings → Server's), which a
    /// profile with none of its own reads titles and summaries in. Left
    /// out while it can't be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    /// The server's version.
    version: &'static str,
    /// The commit it was built from, shortened; left out when the build
    /// didn't know it.
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<&'static str>,
    /// The API versions it answers.
    api_versions: &'static [&'static str],
}

/// What the server is: its name, language, version, build and the API
/// versions it answers.
#[utoipa::path(
    get,
    path = "/server",
    operation_id = "get_server",
    tag = "server",
    responses((status = 200, description = "What the server is", body = ServerInfo)),
    extensions(("x-access" = json!("public"))),
)]
async fn server(State(state): State<AppState>) -> Json<ServerInfo> {
    // A name that can't be read is left out: the page still signs in.
    let name = state.accounts.server_name().await.unwrap_or_else(|err| {
        tracing::error!("the server's name can't be read: {err}");
        None
    });
    let language = match state.catalog.defaults().await {
        Ok(defaults) => Some(defaults.language),
        Err(err) => {
            tracing::error!("the server's language can't be read: {err}");
            None
        }
    };
    Json(ServerInfo {
        name,
        language,
        version: env!("CARGO_PKG_VERSION"),
        commit: state.commit.get().copied(),
        api_versions: API_VERSIONS,
    })
}

/// This document.
#[utoipa::path(
    get,
    path = "/openapi.json",
    operation_id = "get_openapi",
    tag = "server",
    responses((status = 200, description = "The OpenAPI document", content_type = "application/json", body = Object)),
    extensions(("x-access" = json!("public"))),
)]
async fn openapi(State(state): State<AppState>, headers: HeaderMap) -> Response {
    match state.openapi.answer(&headers, state.jobs.cpu(), &state.gzips).await {
        Ok(answer) => answer,
        Err(err) => internal_error!("errors.internal", "the API's document can't be made: {err}"),
    }
}
