//! The Jellyfin-compatible API ([jellyfin.md](../../../specs/jellyfin.md)):
//! Jellyfin's apps, and the apps built for Jellyfin, sign in to the server
//! and play from it as from a Jellyfin server.
//!
//! So far, the first slice of phase 1c that phase 1a takes early, to prove
//! its riskiest path ([the early resume
//! check](../../../specs/jellyfin.md#the-early-resume-check)): signing in
//! with a name and password, what the server is, the movie libraries and
//! their movies, a movie's details and pictures, `PlaybackInfo` as the
//! server's own decision, its streams (the file as it is, or HLS from the
//! transcoder), and the players' reports, which keep the same progress as
//! the server's own players. The rest of the API comes with phase 1c.
//!
//! It is built on the parts' interfaces (`accounts`, `catalog`,
//! `playback`), never on the `api` crate: a route translates Jellyfin's
//! request into the server's terms and the answer back. It answers on the
//! server's own port, in front of the server's API and web client
//! ([`Jellyfin::in_front_of`]), for the paths only Jellyfin's API has.

mod browse;
mod client;
mod cues;
pub mod discovery;
mod erased;
mod favorites;
mod ids;
mod items;
mod languages;
mod lists;
mod live_tv;
mod mixed;
mod moonbase;
mod origins;
mod pictures;
mod play;
mod profile;
mod quick_connect;
mod recordings;
mod sessionless;
mod sessions;
mod shows;
mod socket;
mod syncplay;
mod trickplay;
mod users;
mod watched;

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use accounts::{Accounts, TokenViewer};
use axum::Router;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use catalog::Catalog;
use context::Context;
use i18n::Text;
use playback::Playback;
use playback::downloads::DownloadError;
use tower::ServiceExt;
use tracing::Instrument;

pub use client::Client;
use client::query_value;
pub use discovery::{Discovery, Listening};
use ids::Keys;
pub use socket::{CLOSE_SIGNED_OUT, SESSION_CHECKED_EVERY, UNCHECKED_AT_MOST};

/// The Jellyfin version apps are told. They check it: some take no server
/// older than a recent version, and read three or four numbers only.
pub const VERSION: &str = "12.4.0";
/// The product apps are told, by which they tell Jellyfin from Emby.
pub const PRODUCT: &str = "Jellyfin Server";
/// The name apps show for the server, until the server has a name of its
/// own (first-run setup).
const SERVER_NAME: &str = "Bosh";
/// Request bodies' limit: sign-ins, reports and device profiles are small.
const BODY_LIMIT: usize = 256 * 1024;
/// A socket further behind reads the counted changes to its libraries.
const LIBRARY_CHANGES_KEPT: usize = 64;

/// The first segments of the paths only Jellyfin's API has, lowercase:
/// every family of its API, those answered and those not yet. Requests
/// for them go to this API whatever they carry (a player fetching a stream
/// or a picture sends no header). The web client's own addresses are words
/// Jellyfin has none of (`/setup`, `/sign-in`, `/play/…`), and the
/// server's API is under `/api`.
const ONLY_JELLYFIN: &[&str] = &[
    "albums",
    "artists",
    "audio",
    "auth",
    "backup",
    "branding",
    "channels",
    "clientlog",
    "devices",
    "displaypreferences",
    "environment",
    "fallbackfont",
    "genres",
    "getutctime",
    "items",
    "livestreams",
    "livetv",
    "localization",
    "mediasegments",
    "moonfin",
    "movies",
    "musicgenres",
    "packages",
    "persons",
    "playback",
    "plugins",
    "providers",
    "quickconnect",
    "repositories",
    "scheduledtasks",
    "sessions",
    "shows",
    "socket",
    "songs",
    "startup",
    "studios",
    "syncplay",
    "getutctime",
    "system",
    "tags",
    "trailers",
    "userfavoriteitems",
    "userimage",
    "useritems",
    "userplayeditems",
    "users",
    "userviews",
    "videos",
    "web",
    "years",
];

/// Paths the web client uses too (`/libraries/…`, `/collections/…`,
/// `/search`, `/playlists`) or may one day (`/library/…`): Jellyfin's only
/// with a Jellyfin app's header or token, so reloading the web client's
/// page there opens the page. Jellyfin's own calls under them all sign in.
const SHARED: &[&str] = &["collections", "libraries", "library", "playlists", "search"];

/// The Jellyfin-compatible API. Cheap to clone.
#[derive(Clone)]
pub struct Jellyfin {
    inner: Arc<Inner>,
}

struct Inner {
    context: Context,
    accounts: Accounts,
    catalog: Catalog,
    playback: Playback,
    blobs: Option<metadata::Blobs>,
    /// What each profile may see and play (accounts.md#limits).
    seer: limits::Seer,
    keys: Keys,
    plays: Mutex<play::Plays>,
    progressive: play::progressive::Progress,
    /// Held while a stream starts a play, so requests at once start one.
    starting: tokio::sync::Mutex<()>,
    /// The server's language once read: the server's own API's
    /// (`Api::server_language`), which forgets it when Settings → Server
    /// changes it.
    server_language: i18n::ServerLanguage,
    /// What remotes play on and control: the server's own
    /// ([`Jellyfin::with_targets`]), else this API's alone.
    targets: OnceLock<targets::Targets>,
    syncplay: syncplay::Players,
    groups: OnceLock<Arc<dyn playback::groups::Players<targets::Command>>>,
    /// The apps heard from: what each can do, its socket, and its place
    /// among the targets.
    apps: Mutex<sessions::Apps>,
    /// Held while what an app can do is written with its sign-in, so the
    /// writes go one at a time, each of what memory holds then.
    capabilities_written: tokio::sync::Mutex<()>,
    moonbase: moonbase::Moonbase,
    library_changes: tokio::sync::broadcast::Sender<socket::LibraryChange>,
    /// How often a socket checks its sign-in: set by
    /// [`Jellyfin::with_session_check`].
    session_check: OnceLock<Duration>,
    /// Set when the server stops: sockets close.
    stopping: tokio::sync::watch::Sender<bool>,
    /// Tuning, for Live TV ([`Jellyfin::with_live`]); none without it.
    tuning: OnceLock<live::tuning::Tuning>,
    /// The live streams and programs given out.
    live: Mutex<live_tv::LiveState>,
    /// Recordings, for timers ([`Jellyfin::with_recordings`]); none
    /// without them.
    recordings: OnceLock<live::recordings::Recordings>,
    /// Each token's lists of finished recordings lately, for their next
    /// pages.
    recorded_lists: Mutex<recordings::Lists>,
    /// Each token's shuffle, for paging a random order.
    seeds: Mutex<browse::Seeds>,
    /// Converted downloads' devices, where apps' devices are kept
    /// ([`Jellyfin::with_downloads`]); none without them.
    downloads: OnceLock<playback::Downloads>,
    /// When each app's device was last said to be heard from, so its
    /// requests write it at most every [`APP_DEVICE_SEEN_EVERY`]. By the
    /// app's sign-in, and let go as it signs in again
    /// ([`Jellyfin::app_signed_in`]), which records a device removed since at
    /// once.
    app_devices_seen: Mutex<std::collections::HashMap<uuid::Uuid, i64>>,
    /// The profile's settings, as each token's app last read or sent them.
    settings_told: Mutex<std::collections::HashMap<uuid::Uuid, users::AppSettings>>,
}

/// How often an app's device is said to be heard from, at most.
const APP_DEVICE_SEEN_EVERY: Duration = Duration::from_secs(60 * 60);

impl Jellyfin {
    /// The API over the server's parts. Its ids are keyed with a key
    /// derived from the server's secret key, so they stay the same across
    /// restarts and differ between servers. `server_language` is the one
    /// the server's own API made (`Api::server_language`), which forgets it
    /// when Settings → Server changes it: another would keep an old
    /// language.
    #[allow(clippy::too_many_arguments, reason = "the server's parts it answers over, each required")]
    pub fn new(
        context: Context,
        accounts: Accounts,
        catalog: Catalog,
        playback: Playback,
        blobs: Option<metadata::Blobs>,
        seer: limits::Seer,
        secret_key: &[u8; 32],
        server_language: i18n::ServerLanguage,
    ) -> Self {
        let recorded_lists = Mutex::new(recordings::Lists::new(accounts.sign_ins_ended()));
        Self {
            inner: Arc::new(Inner {
                context,
                accounts,
                catalog,
                playback,
                blobs,
                seer,
                keys: Keys::new(secret_key),
                plays: Mutex::default(),
                progressive: play::progressive::Progress::default(),
                starting: tokio::sync::Mutex::new(()),
                server_language,
                targets: OnceLock::new(),
                groups: OnceLock::new(),
                syncplay: Default::default(),
                apps: Mutex::default(),
                capabilities_written: tokio::sync::Mutex::const_new(()),
                moonbase: moonbase::Moonbase::default(),
                library_changes: tokio::sync::broadcast::Sender::new(LIBRARY_CHANGES_KEPT),
                session_check: OnceLock::new(),
                stopping: tokio::sync::watch::Sender::new(false),
                tuning: OnceLock::new(),
                live: Mutex::default(),
                recordings: OnceLock::new(),
                recorded_lists,
                seeds: Mutex::default(),
                downloads: OnceLock::new(),
                app_devices_seen: Mutex::default(),
                settings_told: Mutex::default(),
            }),
        }
    }

    /// Lists and controls `targets`, the server's own, where Jellyfin apps
    /// join as players (jellyfin.md#sessions-and-remote-control). Called
    /// before the API answers anything.
    pub fn with_targets(self, targets: targets::Targets) -> Self {
        let _ = self.inner.targets.set(targets);
        self
    }

    /// Expose saved destinations through Jellyfin sessions only.
    pub fn with_group_players(self, groups: Arc<dyn playback::groups::Players<targets::Command>>) -> Self {
        let _ = self.inner.groups.set(groups);
        self
    }

    /// Sockets check their sign-in every `every`, not every
    /// [`SESSION_CHECKED_EVERY`]: for tests.
    pub fn with_session_check(self, every: Duration) -> Self {
        let _ = self.inner.session_check.set(every);
        self
    }

    /// The targets apps list and control, and join.
    pub(crate) fn targets(&self) -> &targets::Targets {
        self.inner.targets.get_or_init(targets::Targets::new)
    }

    /// Tells apps whose profile may see `library` that its titles changed
    /// (`LibraryChanged`): after a scan, matching or a refresh.
    pub fn library_changed(&self, library: uuid::Uuid) {
        let _ = self.inner.library_changes.send(socket::LibraryChange::Refresh(library));
    }

    /// Tells apps whose profile may see `library` what changed in it, if
    /// the catalog counted a change there (a collection of it changed in
    /// the web client); nothing when none was (its rows moved).
    pub fn library_may_have_changed(&self, library: uuid::Uuid) {
        let _ = self.inner.library_changes.send(socket::LibraryChange::Counted(library));
    }

    /// Tells Jellyfin apps what changed in each library the web client's
    /// events say may have (its collections changed, or only its rows moved),
    /// as `LibraryChanged`, when the catalog counted a change there.
    pub async fn tell_library_changes(self, mut changes: tokio::sync::broadcast::Receiver<uuid::Uuid>) {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            match changes.recv().await {
                Ok(library) => self.library_may_have_changed(library),
                Err(RecvError::Lagged(_)) => {
                    // A single read from each socket's counters covers the
                    // retained tail too. Subscribe first to keep later writes.
                    changes = changes.resubscribe();
                    let _ = self.inner.library_changes.send(socket::LibraryChange::CatchUp);
                }
                Err(RecvError::Closed) => return,
            }
        }
    }

    /// The server is stopping: sockets close.
    pub fn stop(&self) {
        self.inner.stopping.send_replace(true);
    }

    fn plays(&self) -> MutexGuard<'_, play::Plays> {
        self.inner.plays.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The language of a request whose answer has words: as the server's
    /// own API chooses it (api.md#languages), from the app's
    /// `Accept-Language`, as Jellyfin apps have no profile language here,
    /// else the server's.
    async fn language(&self, accept_language: Option<&str>) -> &'static str {
        if let Some(language) = i18n::asked(None, None, accept_language) {
            return language;
        }
        let setting = async { self.inner.catalog.defaults().await.map(|defaults| defaults.language) };
        let language = self.inner.server_language.get_or_read(setting).await.unwrap_or_else(|err| {
            tracing::warn!("the server's language can't be read, so English is used: {err}");
            None
        });
        language.unwrap_or(i18n::ENGLISH)
    }

    /// The server's id, as Jellyfin writes ids.
    fn server_id(&self) -> String {
        self.inner.keys.server_id()
    }

    /// Every route of this API, with what every answer gets. Paths are
    /// routed in lowercase, as Jellyfin reads them in any case.
    pub fn router(&self) -> Router {
        // What answers at once is given the server's own API's time, which
        // covers reading the request's body: a sign-in sent a byte at a
        // time doesn't hold its connection for ever. Streams, plays and the
        // socket run as long as they take.
        let quick = Router::new()
            .merge(users::routes())
            .merge(syncplay::routes())
            .merge(moonbase::routes())
            .merge(items::routes())
            .merge(lists::routes())
            .merge(browse::routes())
            .merge(shows::routes())
            .merge(watched::routes())
            .merge(favorites::routes())
            .merge(sessions::routes())
            .merge(play::quick_routes())
            .route_layer(middleware::from_fn(time_limit));
        // Signing in and changing a password stay closed to other origins,
        // outside `any_origin`: any site could otherwise have its visitors'
        // browsers guess passwords here (jellyfin.md#other-origins).
        let closed = Router::new()
            .merge(users::password_routes())
            .merge(quick_connect::routes())
            .route_layer(middleware::from_fn(time_limit));
        let routes = Router::new()
            .merge(quick)
            .merge(live_tv::routes())
            .merge(play::routes())
            .merge(trickplay::routes())
            .merge(socket::routes())
            .fallback(|| async { JfError::NotFound })
            .layer(middleware::from_fn(origins::any_origin))
            .merge(closed)
            .layer(axum::extract::DefaultBodyLimit::max(BODY_LIMIT))
            .layer(middleware::from_fn_with_state(self.clone(), every_answer))
            .with_state(self.clone());
        Router::new().fallback(move |request: Request| {
            let routes = routes.clone();
            async move {
                let Ok(response) = routes.oneshot(lowercase_path(request)).await;
                response
            }
        })
    }

    /// `other` (the server's own API and web client) with this API in front
    /// of it, on the same port: a request for a path only Jellyfin's API
    /// has, or for a path both may have with a Jellyfin app's header or
    /// token (or a browser asking whether it may send one), comes here;
    /// everything else goes on to `other`.
    pub fn in_front_of(&self, other: Router) -> Router {
        let mine = self.router();
        Router::new().fallback(move |request: Request| {
            let (mine, other) = (mine.clone(), other.clone());
            async move {
                let to = if is_jellyfin_request(&request) { mine } else { other };
                let Ok(response) = to.oneshot(request).await;
                response
            }
        })
    }
}

fn first_segment(path: &str) -> String {
    path.trim_start_matches('/').split('/').next().unwrap_or_default().to_ascii_lowercase()
}

/// Whether a request on the server's port is this API's.
fn is_jellyfin_request(request: &Request) -> bool {
    let segment = first_segment(request.uri().path());
    if ONLY_JELLYFIN.contains(&segment.as_str()) {
        return true;
    }
    if !SHARED.contains(&segment.as_str()) {
        return false;
    }
    let client = Client::of(request.headers());
    client.app.is_some()
        || client.token.is_some()
        || query_value(request.uri().query(), &["api_key", "apikey"]).is_some()
        || origins::asks_for_an_app(request.method(), request.headers())
}

/// The address a request came with, before its path was put in lowercase.
#[derive(Clone)]
struct AsAsked(Uri);

impl AsAsked {
    /// Part `n` of the path, decoded; a `+` is itself in a path.
    fn part(&self, n: usize) -> Option<String> {
        let part = self.0.path().trim_start_matches('/').split('/').nth(n)?;
        Some(client::percent_decode(&part.replace('+', "%2B")))
    }
}

/// The request with its path in lowercase, a trailing slash left out; as it
/// was is in [`AsAsked`].
fn lowercase_path(mut request: Request) -> Request {
    let asked = AsAsked(request.uri().clone());
    request.extensions_mut().insert(asked);
    let path = request.uri().path();
    let mut fixed = path.to_ascii_lowercase();
    while fixed.len() > 1 && fixed.ends_with('/') {
        fixed.pop();
    }
    if fixed == path {
        return request;
    }
    let path_and_query = match request.uri().query() {
        Some(query) => format!("{fixed}?{query}"),
        None => fixed,
    };
    if let Ok(path_and_query) = axum::http::uri::PathAndQuery::try_from(path_and_query) {
        let mut parts = request.uri().clone().into_parts();
        parts.path_and_query = Some(path_and_query);
        if let Ok(uri) = Uri::from_parts(parts) {
            *request.uri_mut() = uri;
        }
    }
    request
}

/// Each request's id and log span, and what every answer carries: it is
/// data or media, never a page (jellyfin.md#reaching-it).
async fn every_answer(State(jellyfin): State<Jellyfin>, mut request: Request, next: Next) -> Response {
    if request.uri().path() == "/getutctime" {
        request.extensions_mut().insert(syncplay::Received(jellyfin.inner.context.now_ms()));
    }
    let id = jellyfin.inner.context.new_request_id();
    // Never the path: media addresses and queries carry keys and tokens.
    let span = tracing::info_span!("jellyfin", %id, method = %request.method());
    let accept_language =
        request.headers().get(header::ACCEPT_LANGUAGE).and_then(|value| value.to_str().ok()).map(str::to_owned);
    // Scoped, so what it asks of the transcoder carries the id too.
    let mut response = id.scope(next.run(request).instrument(span.clone())).await;
    if let Some(words) = response.extensions().get::<Words>().cloned() {
        let language = jellyfin.language(accept_language.as_deref()).await;
        if language != i18n::ENGLISH {
            response.headers_mut().remove(header::CONTENT_LENGTH);
            *response.body_mut() = axum::body::Body::from(words.render(language));
        }
    }
    span.in_scope(|| tracing::debug!(status = response.status().as_u16(), "answered"));
    let headers = response.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(header::HeaderName::from_static("x-robots-tag"), HeaderValue::from_static("noindex, nofollow"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'; sandbox"),
    );
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-cache"));
    if let Ok(id) = HeaderValue::from_str(&id.to_string()) {
        headers.insert(header::HeaderName::from_static("x-request-id"), id);
    }
    response
}

/// How long an answer that isn't a stream may take, its request's body
/// read included: the server's own API's limit (`api::REQUEST_TIME_LIMIT`).
const TIME_LIMIT: Duration = Duration::from_secs(30);

/// Answers `503` for a request still running after [`TIME_LIMIT`].
async fn time_limit(request: Request, next: Next) -> Response {
    match tokio::time::timeout(TIME_LIMIT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => JfError::Unavailable(Text::new("errors.tookTooLong")).into_response(),
    }
}

/// Jellyfin errors carry a status, sometimes with a message or JSON
/// problem details.
#[derive(Debug)]
pub(crate) enum JfError {
    Unauthorized,
    Forbidden,
    /// Unauthorized, saying why, as a key of the server's catalogs.
    UnauthorizedWhy(&'static str),
    /// Why, as a key of the server's catalogs.
    ForbiddenWhy(&'static str),
    NotFound,
    Conflict,
    MissingItem,
    /// Jellyfin's binding errors name only the parameters the route reads.
    Validation(&'static [&'static str]),
    /// Why, as a key of the server's catalogs (`crates/i18n/locales`).
    BadRequest(&'static str),
    /// Bad, saying why with words to fill in.
    BadRequestWhy(Text),
    /// Too many attempts: try again after this many seconds.
    TooMany(u64),
    Unavailable(Text),
    Internal,
}

/// An error's words, kept on its answer: [`every_answer`] writes them again
/// in the request's language.
#[derive(Clone)]
enum Words {
    Plain(Text),
    MissingItem,
    Validation(&'static [&'static str]),
}

impl Words {
    fn problem(self, status: StatusCode) -> Response {
        let mut response =
            (status, [(header::CONTENT_TYPE, "application/json")], self.render(i18n::ENGLISH)).into_response();
        response.extensions_mut().insert(self);
        response
    }

    /// Keep the problem details clients use, without echoing submitted
    /// values, JSON parser output or server diagnostics.
    fn render(&self, language: &str) -> String {
        use serde_json::json;
        let t = |key| i18n::t(language, key);
        match self {
            Self::Plain(words) => words.render(language),
            Self::MissingItem => json!({
                "type": "https://tools.ietf.org/html/rfc9110#section-15.5.5",
                "title": t("jellyfin.itemNotFound"),
                "status": 404,
            })
            .to_string(),
            Self::Validation(fields) => {
                let mut errors = json!({});
                for &field in *fields {
                    let key = match field {
                        "limit" | "startIndex" => "jellyfin.invalidLimit",
                        "size" => "jellyfin.invalidBitrateSize",
                        "isPlayed" => "jellyfin.invalidPlayed",
                        "itemId" => "jellyfin.invalidItemId",
                        "userDataDto" => "jellyfin.requiredItemData",
                        _ => "jellyfin.invalidItemData",
                    };
                    errors[field] = json!([t(key)]);
                }
                json!({
                    "type": "https://tools.ietf.org/html/rfc9110#section-15.5.1",
                    "title": t("jellyfin.validationErrors"),
                    "status": 400,
                    "errors": errors,
                })
                .to_string()
            }
        }
    }
}

impl IntoResponse for JfError {
    /// In English, with the words kept on the answer for [`every_answer`].
    fn into_response(self) -> Response {
        let retry_after = if let Self::TooMany(seconds) = self { Some(seconds) } else { None };
        let (status, words) = match self {
            Self::MissingItem => return Words::MissingItem.problem(StatusCode::NOT_FOUND),
            Self::Validation(fields) => return Words::Validation(fields).problem(StatusCode::BAD_REQUEST),
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, None),
            Self::Forbidden => (StatusCode::FORBIDDEN, None),
            Self::UnauthorizedWhy(why) => (StatusCode::UNAUTHORIZED, Some(Text::new(why))),
            Self::ForbiddenWhy(why) => (StatusCode::FORBIDDEN, Some(Text::new(why))),
            Self::NotFound => (StatusCode::NOT_FOUND, None),
            Self::Conflict => (StatusCode::CONFLICT, None),
            Self::BadRequest(why) => (StatusCode::BAD_REQUEST, Some(Text::new(why))),
            Self::BadRequestWhy(why) => (StatusCode::BAD_REQUEST, Some(why)),
            Self::TooMany(_) => (StatusCode::TOO_MANY_REQUESTS, Some(Text::new("jellyfin.tooManyAttempts"))),
            Self::Unavailable(why) => (StatusCode::SERVICE_UNAVAILABLE, Some(why)),
            Self::Internal => (StatusCode::INTERNAL_SERVER_ERROR, None),
        };
        let text = words.as_ref().map(|words| words.render(i18n::ENGLISH)).unwrap_or_default();
        let mut response = (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response();
        if let Some(seconds) = retry_after {
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        if let Some(words) = words {
            response.extensions_mut().insert(Words::Plain(words));
        }
        response
    }
}

impl From<catalog::CatalogError> for JfError {
    fn from(err: catalog::CatalogError) -> Self {
        tracing::error!("the Jellyfin-compatible API can't read the catalog: {err}");
        Self::Internal
    }
}

impl From<accounts::AccountsError> for JfError {
    fn from(err: accounts::AccountsError) -> Self {
        tracing::error!("the Jellyfin-compatible API can't read the accounts: {err}");
        Self::Internal
    }
}

pub(crate) type JfResult<T> = Result<T, JfError>;

/// The caller: a Jellyfin token, which is the only kind this API takes,
/// wherever the app put it (its `Authorization` header, `X-Emby-Token`,
/// `X-MediaBrowser-Token`, or `api_key` in the query).
pub(crate) struct Caller {
    pub(crate) token: TokenViewer,
    /// What its profile may see and play: every listing, item, picture and
    /// play goes through it, and a work it doesn't see isn't there.
    pub(crate) limits: limits::Effective,
    /// The app's device, among the account's devices.
    pub(crate) app_device: uuid::Uuid,
    /// Where it asks from ([`proxies::Client`]): its plays are home or away by
    /// it.
    pub(crate) address: Option<std::net::IpAddr>,
    pub(crate) path_home: Option<bool>,
    /// Whether it's a Google Cast receiver, handed its app's token: what it
    /// plays isn't what its app does ([`sessions::handed_on`]).
    pub(crate) receiver: bool,
    pub(crate) same_device: bool,
}

impl Caller {
    /// Whether its profile downloads files as they are on this app's
    /// device (jellyfin.md#downloads).
    pub(crate) fn downloads(&self) -> bool {
        downloads_on(&self.limits, self.app_device)
    }
}

/// Whether `limits` let a profile download on an app's `device`: it
/// downloads at all, on any device or on chosen ones that include it.
pub(crate) fn downloads_on(limits: &limits::Effective, device: uuid::Uuid) -> bool {
    limits.playing.downloads && limits.downloading.to(device)
}

impl Jellyfin {
    /// Keeps apps' devices among the account's devices, which a profile's
    /// downloads may be limited to (jellyfin.md#downloads).
    pub fn with_downloads(self, downloads: playback::Downloads) -> Self {
        let _ = self.inner.downloads.set(downloads);
        self
    }

    /// `token`'s app's device.
    pub(crate) fn app_device(&self, token: &TokenViewer) -> uuid::Uuid {
        self.inner.keys.app_device(token.account, &token.device_id)
    }

    /// The name the person gave `token`'s app's device
    /// (playback.md#an-accounts-devices), as it is now; `None` when it
    /// can't be read.
    pub(crate) async fn app_device_naming(&self, token: &TokenViewer) -> Option<playback::downloads::Naming> {
        let downloads = self.inner.downloads.get()?;
        downloads
            .naming(token.account, self.app_device(token), true)
            .await
            .inspect_err(|err| tracing::warn!("an app's device's name can't be read: {err}"))
            .ok()
    }

    /// `token`'s app is connected, until what's given back is dropped: its
    /// device's record doesn't make way for another's.
    pub(crate) fn app_device_open(&self, token: &TokenViewer) -> Option<playback::downloads::OpenDevice> {
        self.inner.downloads.get().map(|d| d.device_open(token.account, self.app_device(token)))
    }

    fn app_devices_seen(&self) -> MutexGuard<'_, std::collections::HashMap<uuid::Uuid, i64>> {
        self.inner.app_devices_seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An app signed in, its sign-in `id` new or going on by a new token. What
    /// it plays goes on with the sign-in, but the app starts anew, as it may
    /// have been started again: what it can do and shows as a target is
    /// forgotten until it says so, and its device is recorded at its next
    /// request, however lately it was.
    pub(crate) fn app_signed_in(&self, id: uuid::Uuid) {
        self.forget_app(id);
        self.app_devices_seen().remove(&id);
    }

    /// Says `token`'s app's device was heard from, at most every
    /// [`APP_DEVICE_SEEN_EVERY`]; one the app gives no id for isn't kept.
    async fn app_device_seen(&self, token: &TokenViewer, device: uuid::Uuid) {
        let Some(downloads) = self.inner.downloads.get() else { return };
        if token.device_id.is_empty() {
            return;
        }
        let now = self.inner.context.now_ms();
        let every = i64::try_from(APP_DEVICE_SEEN_EVERY.as_millis()).unwrap_or(i64::MAX);
        {
            let mut seen = self.app_devices_seen();
            if seen.get(&token.id).is_some_and(|at| now - at < every) {
                return;
            }
            // Those long since are let go, so the map stays small.
            seen.retain(|_, at| now - *at < every);
            seen.insert(token.id, now);
        }
        // Of its own, so a request dropped as it waits for the database is
        // recorded all the same.
        let (jellyfin, downloads, token) = (self.clone(), downloads.clone(), token.clone());
        let recording = tokio::spawn(async move {
            // An error or a panic has it tried again at its next request, not
            // an hour on.
            let mut unrecorded = Unrecorded { jellyfin: &jellyfin, token: Some(token.id) };
            match jellyfin.record_app_device(&downloads, &token, device).await {
                Ok(()) => unrecorded.token = None,
                Err(err) => tracing::warn!("an app's device can't be kept: {err}"),
            }
        });
        let _ = recording.await;
    }

    /// Records `token`'s app's `device`, if there's room. Removing a device
    /// ends its sign-ins in the same change: one whose sign-in ended stays
    /// removed.
    async fn record_app_device(
        &self,
        downloads: &playback::Downloads,
        token: &TokenViewer,
        device: uuid::Uuid,
    ) -> Result<(), DownloadError> {
        let Some(tx) = self.inner.accounts.write_for_jellyfin_token(token.id).await? else { return Ok(()) };
        match downloads.app_device(tx, token.account, device, &token.app, &token.device, &token.device_id).await {
            Err(DownloadError::TooManyDevices) => Ok(()),
            recorded => recorded,
        }
    }

    /// `token`'s app connected, its device open already
    /// ([`Self::app_device_open`]): recorded now if it isn't, however lately
    /// it was heard from. It made way for another's since, or there was no
    /// room for it.
    pub(crate) async fn app_device_connected(&self, token: &TokenViewer) {
        let Some(downloads) = self.inner.downloads.get() else { return };
        let device = self.app_device(token);
        match downloads.recorded(token.account, device).await {
            Ok(true) => {}
            Ok(false) => {
                self.app_devices_seen().remove(&token.id);
                self.app_device_seen(token, device).await;
            }
            Err(err) => tracing::warn!("whether an app's device is kept can't be read: {err}"),
        }
    }

    /// What applies to `token`'s profile now.
    pub(crate) async fn limits_of(&self, token: &TokenViewer) -> JfResult<limits::Effective> {
        self.effective(token.profile, token.role.is_admin()).await
    }

    /// What applies to `profile` now, an administrator's if `admin`.
    pub(crate) async fn effective(&self, profile: uuid::Uuid, admin: bool) -> JfResult<limits::Effective> {
        self.inner.seer.effective(profile, admin).await.map_err(|err| {
            tracing::error!("the Jellyfin-compatible API can't read a profile's limits: {err}");
            JfError::Internal
        })
    }
}

/// An app's device being recorded: `token`'s mark as heard from is let go
/// when this is dropped, unless it's taken out first.
struct Unrecorded<'a> {
    jellyfin: &'a Jellyfin,
    token: Option<uuid::Uuid>,
}

impl Drop for Unrecorded<'_> {
    fn drop(&mut self) {
        if let Some(token) = self.token {
            self.jellyfin.app_devices_seen().remove(&token);
        }
    }
}

impl FromRequestParts<Jellyfin> for Caller {
    type Rejection = JfError;

    async fn from_request_parts(parts: &mut Parts, jellyfin: &Jellyfin) -> Result<Self, Self::Rejection> {
        let client = Client::of(&parts.headers);
        let token = request_token(parts, &client).ok_or(JfError::Unauthorized)?;
        let token = jellyfin.inner.accounts.jellyfin_token(&token).await?.ok_or(JfError::Unauthorized)?;
        let limits = jellyfin.limits_of(&token).await?;
        // What's sent counts for its profile and app (Activity's network).
        playback::traffic::name(token.profile, || {
            Some(playback::traffic::Device::from(&jellyfin.client_of(&token, None)))
        });
        let app_device = jellyfin.app_device(&token);
        jellyfin.app_device_seen(&token, app_device).await;
        let same_device = client.device_id.as_ref().is_none_or(|id| *id == token.device_id);
        let receiver = sessions::handed_on(&token, &client);
        let client = proxies::Client::of_request(&parts.extensions);
        Ok(Self {
            token,
            limits,
            app_device,
            address: client.address,
            path_home: client.path_home,
            receiver,
            same_device,
        })
    }
}

/// The token a request presents, unchecked: for signing out, which a
/// token that can do nothing else may still do.
pub(crate) struct Presented(pub(crate) String);

impl FromRequestParts<Jellyfin> for Presented {
    type Rejection = JfError;

    async fn from_request_parts(parts: &mut Parts, _: &Jellyfin) -> Result<Self, Self::Rejection> {
        let client = Client::of(&parts.headers);
        request_token(parts, &client).map(Self).ok_or(JfError::Unauthorized)
    }
}

/// The token of a request, wherever its app put it.
fn request_token(parts: &Parts, client: &Client) -> Option<String> {
    client.token.clone().or_else(|| query_value(parts.uri.query(), &["api_key", "apikey"]))
}

/// The caller of a request that may also come without a token (a stream):
/// `None` without one, `401` for one that doesn't work.
pub(crate) struct MaybeCaller(pub(crate) Option<Caller>);

impl FromRequestParts<Jellyfin> for MaybeCaller {
    type Rejection = JfError;

    async fn from_request_parts(parts: &mut Parts, jellyfin: &Jellyfin) -> Result<Self, Self::Rejection> {
        let client = Client::of(&parts.headers);
        if request_token(parts, &client).is_none() {
            return Ok(Self(None));
        }
        Caller::from_request_parts(parts, jellyfin).await.map(|caller| Self(Some(caller)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(uri: &str, headers: &[(&str, &str)]) -> Request {
        let mut builder = Request::builder().uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(axum::body::Body::empty()).unwrap()
    }

    #[test]
    fn its_requests_are_told_from_the_servers_own() {
        for uri in ["/System/Info/Public", "/Items/abc/Images/Primary", "/videos/abc/stream", "/socket", "/Users/Me"] {
            assert!(is_jellyfin_request(&request(uri, &[])), "{uri}");
        }
        for uri in ["/", "/play/12", "/sign-in", "/setup?code=x", "/api/v1/server", "/health/ready", "/assets/x.js"] {
            assert!(!is_jellyfin_request(&request(uri, &[])), "{uri}: the server's own");
        }
        let auth = [("Authorization", r#"MediaBrowser Client="Swiftfin", Token="t""#)];
        assert!(is_jellyfin_request(&request("/Search/Hints?searchTerm=x", &auth)));
        assert!(is_jellyfin_request(&request("/Playlists/abc/Items?api_key=t", &[])));
        assert!(!is_jellyfin_request(&request("/search", &[])), "the web client's, without a Jellyfin header");
        // The web client's pages, reloaded: a library's tabs and a collection.
        for uri in ["/libraries/abc", "/libraries/abc/recommended", "/collections/abc"] {
            assert!(!is_jellyfin_request(&request(uri, &[])), "{uri}: the web client's, without a Jellyfin header");
        }
        assert!(is_jellyfin_request(&request("/Libraries/AvailableOptions", &auth)));
        assert!(is_jellyfin_request(&request("/Collections?Name=x&api_key=t", &[])));
        assert!(!is_jellyfin_request(&request("/api/v1/libraries", &auth)), "the server's API, whatever it carries");
    }

    #[test]
    fn a_browser_asking_first_is_told_by_the_headers_it_asks_for() {
        let asking = |uri: &str, headers: &str| {
            let asked = [
                ("Origin", "https://receiver.example"),
                ("Access-Control-Request-Method", "GET"),
                ("Access-Control-Request-Headers", headers),
            ];
            let mut request = request(uri, &asked);
            *request.method_mut() = axum::http::Method::OPTIONS;
            request
        };
        assert!(is_jellyfin_request(&asking("/Playlists/abc/Items", "authorization")));
        assert!(is_jellyfin_request(&asking("/Library/MediaFolders", "content-type, X-Emby-Token")));
        assert!(is_jellyfin_request(&asking("/Search/Hints", "content-type,x-mediabrowser-token")));
        assert!(!is_jellyfin_request(&asking("/playlists", "content-type")), "the web client's");
        assert!(!is_jellyfin_request(&asking("/api/v1/playlists", "authorization")), "the server's API");
        let get = request("/playlists", &[("Access-Control-Request-Headers", "authorization")]);
        assert!(!is_jellyfin_request(&get), "not asking first");
    }

    #[test]
    fn paths_are_routed_in_lowercase() {
        let fixed = lowercase_path(request("/Users/AuthenticateByName/?x=Y", &[]));
        assert_eq!(fixed.uri(), "/users/authenticatebyname?x=Y");
    }

    /// A server with Sam's account, and Sam's app signed in to it.
    pub(super) async fn signed_in() -> (tempfile::TempDir, db::Db, Jellyfin, TokenViewer, accounts::JellyfinToken) {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        let context = Context::new(clock, Arc::new(context::SeededRandom::new(3)));
        let accounts = Accounts::new(context.clone(), db.clone());
        let from =
            accounts::Device { user_agent: "test".into(), address: None, path_home: None, address_outside: false };
        let code = accounts.setup_code().await.unwrap().unwrap();
        let password = "correct horse battery";
        accounts.setup(&code, "sam", password, None, &from).await.unwrap();
        let app = accounts::AppDevice {
            app: "Swiftfin".into(),
            device: "iPad".into(),
            device_id: "ipad-1".into(),
            version: "1.3".into(),
        };
        let login = accounts.jellyfin_sign_in("sam", password, &app, &from).await.unwrap();
        let token = accounts.jellyfin_token_by_id(login.id).await.unwrap().unwrap();
        let connections = integrations::Connections::new(
            context.clone(),
            db.clone(),
            integrations::Registry::new(),
            integrations::SecretKey::derive(&[1; 32]),
            dir.path().join("connections"),
        );
        let catalog = Catalog::new(context.clone(), db.clone());
        let playback =
            Playback::new(context.clone(), db.clone(), catalog.clone(), connections, playback::Transcoders::new());
        let downloads = playback::Downloads::new(playback.clone(), dir.path().join("conversions"));
        let limits = limits::ProfileLimits::new(context.clone(), db.clone());
        let seer = limits::Seer::new(limits, Arc::new(accounts.clone()));
        let language = i18n::ServerLanguage::new();
        let jellyfin = Jellyfin::new(context, accounts, catalog, playback, None, seer, &[5; 32], language)
            .with_downloads(downloads);
        (dir, db, jellyfin, token, login.token)
    }

    /// A second overflow at the socket could mask the first. Check what the
    /// forwarder alone sends before the sockets start reading.
    #[tokio::test]
    async fn forwarder_lag_gives_sockets_one_catch_up() {
        let (_dir, _db, jellyfin, ..) = signed_in().await;
        let (hub, changes) = tokio::sync::broadcast::channel(256);
        let mut socket = jellyfin.inner.library_changes.subscribe();
        for n in 0..257 {
            hub.send(uuid::Uuid::from_u128(n)).unwrap();
        }
        drop(hub);
        jellyfin.tell_library_changes(changes).await;
        assert_eq!(socket.len(), 1);
        assert!(matches!(socket.try_recv(), Ok(socket::LibraryChange::CatchUp)));
    }

    async fn recorded(jellyfin: &Jellyfin, token: &TokenViewer) -> bool {
        let downloads = jellyfin.inner.downloads.get().unwrap();
        downloads.recorded(token.account, jellyfin.app_device(token)).await.unwrap()
    }

    /// Its record and its sign-in go as one: neither a request that waits
    /// for that nor the socket opening after it brings the record back.
    #[tokio::test]
    async fn an_apps_device_removed_as_it_is_heard_from_stays_removed() {
        let (_dir, db, jellyfin, token, _) = signed_in().await;
        let device = jellyfin.app_device(&token);
        jellyfin.app_device_seen(&token, device).await;
        assert!(recorded(&jellyfin, &token).await);
        // An hour on, for what it was last heard from.
        jellyfin.app_devices_seen().clear();
        let mut tx = db.write().await.unwrap();
        let downloads = jellyfin.inner.downloads.get().unwrap();
        let removed = downloads.remove_device(&mut tx, token.account, device).await.unwrap();
        jellyfin.inner.accounts.end_jellyfin_device(&mut tx, token.account, &token.device_id).await.unwrap();
        tokio::join!(biased; jellyfin.app_device_seen(&token, device), async { tx.commit().await.unwrap() });
        downloads.device_removed(removed).await;
        assert!(!recorded(&jellyfin, &token).await, "asked for something");
        jellyfin.app_device_connected(&token).await;
        assert!(!recorded(&jellyfin, &token).await, "connected");
    }

    /// A request dropped while the database is busy has its app's device
    /// recorded all the same, not an hour on.
    #[tokio::test]
    async fn an_apps_device_is_recorded_though_its_request_is_dropped() {
        let (_dir, db, jellyfin, token, _) = signed_in().await;
        let device = jellyfin.app_device(&token);
        let busy = db.write().await.unwrap();
        tokio::select! {
            biased;
            () = jellyfin.app_device_seen(&token, device) => unreachable!("the database is busy"),
            () = std::future::ready(()) => {}
        }
        drop(busy);
        let kept = async {
            while !recorded(&jellyfin, &token).await {
                jellyfin.app_device_seen(&token, device).await;
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), kept).await.expect("recorded");
    }
}
