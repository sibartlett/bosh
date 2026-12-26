//! What Radarr's and Sonarr's v3 APIs share, for the `radarr` and `sonarr`
//! integrations ([integrations.md](../../../specs/integrations.md#crates)):
//! both come from one code base, so a connection's settings, its key,
//! opening it, its health, root folders, quality profiles, the queue, the
//! history and commands are read the same way. Each integration adds its
//! own titles: Radarr's movies, Sonarr's series and episodes.
//!
//! A connection's settings are the service's address (its URL base
//! included, `http://nas:7878/radarr`), its API key (a secret, sent as
//! `X-Api-Key`), and the root folder and quality profile titles are added
//! in: without them, the first the service lists. Opening reads the
//! service's status, so a key it refuses, or the other service's address,
//! is said at once ("Test").
//!
//! The services' answers are untrusted: each is bounded in size and read
//! into types that take only what's used. What they say in words (a
//! health warning, why a download failed) is never passed on as it is.

#[cfg(feature = "test-util")]
pub mod fake;

use std::fmt;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use automation_api::{
    CommandId, Event, EventKind, Failure, Fulfiller, FulfillerError, HISTORY_AT_MOST, QUEUE_AT_MOST, QualityProfile,
    QueueState, Queued, RootFolder, Searching, TEXT_AT_MOST,
};
use integrations::{
    BoxFuture, Call, Config, Connection, ConnectionContext, Fact, HeaderValue, Health, Limits, Method, OpenError,
    OutsideClient, OutsideError, Reason, Role, RoleHandle, Secrets, StatusCode, Summary,
};
use reqwest::header::HeaderName;
use schemars::Schema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use url::Url;

/// The setting that holds the service's address.
pub const ADDRESS: &str = "address";
/// The secret that holds the service's API key.
pub const API_KEY: &str = "api_key";
/// The setting that holds the root folder titles are added in.
pub const ROOT_FOLDER: &str = "root_folder";
/// The setting that holds the quality profile titles are added in.
pub const QUALITY_PROFILE: &str = "quality_profile";

/// The largest answer read: a title, a list of folders or profiles.
pub const ANSWER_AT_MOST: usize = 8 * 1024 * 1024;
/// The largest list read: a large library's titles, with each title's
/// pictures and other names, the queue, or a history.
pub const TITLES_ANSWER_AT_MOST: usize = 64 * 1024 * 1024;
/// How long one call may take: adding a title waits on the service's
/// look-up.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Which service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum App {
    Radarr,
    Sonarr,
}

impl App {
    /// The integration's id, and what its keys start with: `radarr`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Radarr => "radarr",
            Self::Sonarr => "sonarr",
        }
    }

    /// The name its status gives (`appName`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Radarr => "Radarr",
            Self::Sonarr => "Sonarr",
        }
    }

    /// The query a list of the queue or history takes to say which title
    /// and episode each is of.
    fn include(self) -> (&'static str, &'static str) {
        match self {
            Self::Radarr => ("includeMovie", "false"),
            Self::Sonarr => ("includeEpisode", "true"),
        }
    }
}

/// The settings both services take: the address and, if chosen, where
/// titles go and in what quality. The key is a secret.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    address: String,
    #[serde(default)]
    root_folder: Option<String>,
    #[serde(default)]
    quality_profile: Option<i64>,
}

/// Both services' settings, as JSON Schema: titles and descriptions are
/// keys of the server's catalogs (`connections.integrations.{radarr,sonarr}`).
pub fn config_schema(app: App) -> Schema {
    let [address, address_help, api_key, api_key_help, root_folder, root_folder_help, quality, quality_help] = match app
    {
        App::Radarr => [
            "connections.integrations.radarr.address",
            "connections.integrations.radarr.addressHelp",
            "connections.integrations.radarr.apiKey",
            "connections.integrations.radarr.apiKeyHelp",
            "connections.integrations.radarr.rootFolder",
            "connections.integrations.radarr.rootFolderHelp",
            "connections.integrations.radarr.qualityProfile",
            "connections.integrations.radarr.qualityProfileHelp",
        ],
        App::Sonarr => [
            "connections.integrations.sonarr.address",
            "connections.integrations.sonarr.addressHelp",
            "connections.integrations.sonarr.apiKey",
            "connections.integrations.sonarr.apiKeyHelp",
            "connections.integrations.sonarr.rootFolder",
            "connections.integrations.sonarr.rootFolderHelp",
            "connections.integrations.sonarr.qualityProfile",
            "connections.integrations.sonarr.qualityProfileHelp",
        ],
    };
    let schema = serde_json::json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            ADDRESS: { "type": "string", "title": address, "description": address_help },
            API_KEY: { "type": "string", "title": api_key, "description": api_key_help, "writeOnly": true },
            ROOT_FOLDER: { "type": "string", "title": root_folder, "description": root_folder_help },
            QUALITY_PROFILE: { "type": "integer", "title": quality, "description": quality_help },
        },
        "required": [ADDRESS, API_KEY],
    });
    match schema {
        Value::Object(map) => Schema::from(map),
        _ => Schema::default(),
    }
}

/// The service's address from the settings: http or https, with a host
/// and no sign-in in it, ending in `/` so the API's paths go under its URL
/// base.
pub fn address(config: &Config) -> Option<Url> {
    config.parse::<Settings>().ok().and_then(|settings| base(&settings.address))
}

fn base(text: &str) -> Option<Url> {
    let mut url = Url::parse(text.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    let path = format!("{}/", url.path().trim_end_matches('/'));
    url.set_path(&path);
    Some(url)
}

/// What both services' connections are limited to: they're the owner's
/// own, usually on the local network, and say nothing of limits.
pub fn limits() -> Limits {
    Limits { per_window: 20, window: Duration::from_secs(1), at_once: 4 }
}

/// Where titles a connection adds go, and in what quality: the service's
/// own ids, checked when it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chosen {
    pub root_folder: String,
    pub quality_profile: i64,
}

/// What the service says it is.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(default)]
    pub app_name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

impl Status {
    /// The version's first number: `4` for Sonarr 4.0.10.
    pub fn major(&self) -> Option<u32> {
        self.version.as_deref()?.split('.').next()?.parse().ok()
    }
}

/// An open connection to the service: its address and key.
pub struct Client {
    app: App,
    http: OutsideClient,
    base: Url,
    key: HeaderValue,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").field("app", &self.app).finish_non_exhaustive()
    }
}

/// A connection that opened: its client, what titles go in, what the
/// service said of itself, and what "Test" shows.
pub struct Opening {
    pub client: Arc<Client>,
    pub chosen: Chosen,
    pub status: Status,
    pub summary: Summary,
}

/// The services built as Radarr and Sonarr are, which answer the same
/// status call with their own names.
const SIBLINGS: [&str; 6] = ["Radarr", "Sonarr", "Lidarr", "Readarr", "Prowlarr", "Whisparr"];

/// Checks the settings, reads the service's status, and chooses the root
/// folder and quality profile: those set, which it must have, or its
/// first.
pub async fn open(app: App, cx: &ConnectionContext, config: &Config, secrets: &Secrets) -> Result<Opening, OpenError> {
    let reason = |key: &str| OpenError::new(Reason::new(key));
    let settings: Settings = config.parse().map_err(|_| reason("settings_invalid"))?;
    let base = base(&settings.address).ok_or_else(|| reason("fulfiller.address_not_web"))?;
    let key = secrets.get(API_KEY).map(|key| key.expose().trim().to_owned()).filter(|key| !key.is_empty());
    let key = key.ok_or_else(|| reason("settings_invalid"))?;
    let mut key = HeaderValue::from_str(&key).map_err(|_| reason("fulfiller.key_refused"))?;
    key.set_sensitive(true);
    let client = Arc::new(Client { app, http: cx.http.clone(), base, key });
    let failed = |err: FulfillerError| open_failed(app, cx, &err);
    let status = client.status().await.map_err(failed)?;
    match status.app_name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) if name.eq_ignore_ascii_case(app.name()) => {}
        // Another service: named only if it's one Bosh knows, as a reason
        // never carries the service's own words.
        Some(name) => {
            let known = SIBLINGS.iter().find(|known| known.eq_ignore_ascii_case(name));
            return Err(match known {
                Some(known) => OpenError::new(Reason::new("fulfiller.not_the_service").with("found", *known)),
                None => reason("fulfiller.not_as_the_service"),
            });
        }
        // Early builds of v3 don't say: told apart by how they name files.
        None => {
            let naming: Value = client.get(&["config", "naming"], &[], ANSWER_AT_MOST).await.map_err(failed)?;
            let field = match app {
                App::Radarr => "standardMovieFormat",
                App::Sonarr => "standardEpisodeFormat",
            };
            if naming.get(field).is_none() {
                return Err(reason("fulfiller.not_as_the_service"));
            }
        }
    }
    let (folders, profiles) =
        futures_util::future::try_join(client.root_folders(), client.quality_profiles()).await.map_err(failed)?;
    // A folder or profile chosen that's gone opens all the same: the
    // connection is degraded, by its health, until it's back or another
    // is chosen.
    let mut found = Fact::new("fulfiller.found").with("service", app.name());
    if let Some(version) = &status.version {
        found = found.with("version", bounded(version, 40));
    }
    let mut facts = vec![found];
    let root_folder = match settings.root_folder.map(|f| f.trim().to_owned()).filter(|f| !f.is_empty()) {
        Some(chosen) if folders.iter().any(|f| f.path == chosen && f.accessible) => {
            facts.push(Fact::new("fulfiller.root_folder").with("path", chosen.clone()));
            chosen
        }
        Some(chosen) => {
            facts.push(Fact::new("fulfiller.root_folder_gone").with("path", chosen.clone()));
            chosen
        }
        None => {
            let first = folders.iter().find(|f| f.accessible).or(folders.first());
            let first = first.ok_or_else(|| reason("fulfiller.no_root_folders"))?;
            let key = if first.accessible { "fulfiller.root_folder" } else { "fulfiller.root_folder_gone" };
            facts.push(Fact::new(key).with("path", first.path.clone()));
            first.path.clone()
        }
    };
    let quality_profile = match settings.quality_profile {
        Some(chosen) => {
            match profiles.iter().find(|p| p.id == chosen) {
                Some(profile) => facts.push(Fact::new("fulfiller.quality_profile").with("name", profile.name.clone())),
                None => facts.push(Fact::new("fulfiller.quality_profile_gone").with("id", chosen.to_string())),
            }
            chosen
        }
        None => {
            let first = profiles.first().ok_or_else(|| reason("fulfiller.no_quality_profiles"))?;
            facts.push(Fact::new("fulfiller.quality_profile").with("name", first.name.clone()));
            first.id
        }
    };
    let summary = Summary { facts };
    let chosen = Chosen { root_folder, quality_profile };
    Ok(Opening { client, chosen, status, summary })
}

/// Why the service doesn't open, from what a call to it came back with.
pub fn open_failed(app: App, cx: &ConnectionContext, err: &FulfillerError) -> OpenError {
    cx.log.info(&format!("{} can't be opened: {err}", app.name()));
    OpenError::new(Reason::new(why_not(err)))
}

/// Why the service can't be used: it refuses the key, it answers that it's
/// busy or failing, something else answers, or nothing does.
fn why_not(err: &FulfillerError) -> &'static str {
    match err {
        FulfillerError::Refused => "fulfiller.key_refused",
        FulfillerError::Failing(_) => automation_api::FAILING,
        // Something answered, but not as the service would.
        FulfillerError::Malformed(_) | FulfillerError::NotFound | FulfillerError::Rejected(_) => {
            "fulfiller.not_as_the_service"
        }
        FulfillerError::Unavailable(_) | FulfillerError::Exists(_) => "cant_connect",
    }
}

/// A health check's answer, from the service's own: offline while it can't
/// be reached, fails or refuses the key; degraded while the root folder or
/// quality profile chosen has gone, or the service reports errors of its
/// own (a download client or indexer it can't reach).
pub async fn health(client: &Client, chosen: &Chosen) -> Health {
    let (folders, profiles, issues) =
        futures_util::future::join3(client.root_folders(), client.quality_profiles(), client.issues()).await;
    let (folders, profiles, errors) = match (folders, profiles, issues) {
        (Ok(folders), Ok(profiles), Ok(errors)) => (folders, profiles, errors),
        (Err(err), _, _) | (_, Err(err), _) | (_, _, Err(err)) => {
            return Health::offline(Reason::new(why_not(&err)));
        }
    };
    if !folders.iter().any(|f| f.path == chosen.root_folder && f.accessible) {
        Health::Degraded { reason: Reason::new("fulfiller.root_folder_gone") }
    } else if !profiles.iter().any(|p| p.id == chosen.quality_profile) {
        Health::Degraded { reason: Reason::new("fulfiller.quality_profile_gone") }
    } else if errors > 0 {
        Health::Degraded { reason: Reason::new("fulfiller.errors").with("count", errors.to_string()) }
    } else {
        Health::Online
    }
}

/// A connection to Radarr or Sonarr, whose `Fulfiller` role is `F`: its
/// health is the service's ([`health`]).
pub struct FulfillerConnection<F> {
    pub fulfiller: Arc<F>,
    pub client: Arc<Client>,
    pub chosen: Chosen,
    pub roles: Vec<Role>,
}

impl<F: Fulfiller + 'static> Connection for FulfillerConnection<F> {
    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(health(&self.client, &self.chosen))
    }

    fn role(&self, role: Role) -> Option<RoleHandle> {
        (role == Role::Fulfiller && self.roles.contains(&role))
            .then(|| automation_api::fulfiller_handle(self.fulfiller.clone()))
    }
}

/// `text` trimmed, and cut to at most `chars` characters.
pub fn bounded(text: &str, chars: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(chars) {
        Some((at, _)) => text[..at].trim_end().to_owned(),
        None => text.to_owned(),
    }
}

/// An ISO 8601 time, as both services write them, in milliseconds since
/// 1970; `None` for none, or for .NET's "no date" (year 1).
pub fn millis(text: Option<&str>) -> Option<i64> {
    /// 1900-01-01: both say "never" with the year 1, and nothing they
    /// date comes before this.
    const EARLIEST: i64 = -2_208_988_800_000;
    let ms = jiff::Timestamp::from_str(text?).ok()?.as_millisecond();
    (ms >= EARLIEST).then_some(ms)
}

/// What both services say a root folder is.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireFolder {
    path: String,
    #[serde(default = "yes")]
    accessible: bool,
    #[serde(default)]
    free_space: Option<i64>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct WireProfile {
    id: i64,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireIssue {
    #[serde(rename = "type", default)]
    kind: Option<String>,
}

/// A queue's page.
#[derive(Deserialize)]
struct WireQueue {
    #[serde(default)]
    records: Vec<WireQueued>,
}

/// A page of the history, newest first.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireHistory {
    #[serde(default)]
    records: Vec<WireEvent>,
    #[serde(default)]
    total_records: Option<u64>,
}

/// How many history events a page holds: a page is read at a time, so a
/// long window never needs one answer the service can't give in time.
pub const HISTORY_PAGE: usize = 250;

/// An episode a queued download or a history event is of.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireEpisodeRef {
    season_number: u32,
    episode_number: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireQueued {
    #[serde(default)]
    movie_id: Option<i64>,
    #[serde(default)]
    series_id: Option<i64>,
    #[serde(default)]
    episode: Option<WireEpisodeRef>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    tracked_download_status: Option<String>,
    #[serde(default)]
    tracked_download_state: Option<String>,
    #[serde(default)]
    size: Option<f64>,
    #[serde(default)]
    sizeleft: Option<f64>,
    #[serde(default)]
    estimated_completion_time: Option<String>,
    #[serde(default)]
    download_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireEvent {
    #[serde(default)]
    movie_id: Option<i64>,
    #[serde(default)]
    series_id: Option<i64>,
    #[serde(default)]
    episode: Option<WireEpisodeRef>,
    #[serde(default)]
    event_type: Option<String>,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    download_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireCommand {
    #[serde(default)]
    id: Option<i64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    body: Option<WireCommandBody>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct WireCommandBody {
    #[serde(default)]
    movie_ids: Vec<i64>,
    #[serde(default)]
    series_id: Option<i64>,
    #[serde(default)]
    season_number: Option<u32>,
    #[serde(default)]
    episode_ids: Vec<i64>,
}

fn as_bytes(value: Option<f64>) -> Option<u64> {
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a size checked to be in range")]
    value.filter(|v| v.is_finite() && *v >= 0.0 && *v < 1e18).map(|v| v as u64)
}

impl WireQueued {
    fn read(self) -> Option<Queued> {
        let title = self.movie_id.or(self.series_id).filter(|id| *id > 0)?;
        let (size, left) = (as_bytes(self.size), as_bytes(self.sizeleft));
        let state = match (self.tracked_download_state.as_deref(), self.tracked_download_status.as_deref()) {
            (Some("failed" | "failedPending"), _) => QueueState::Failed(Failure::DownloadFailed),
            (Some("ignored"), _) => QueueState::Failed(Failure::Ignored),
            (Some("importBlocked"), _) => QueueState::Failed(Failure::ImportBlocked),
            // Done downloading, but the service reports it can't go on.
            (Some("importPending"), Some("warning" | "error")) => QueueState::Failed(Failure::ImportBlocked),
            (Some("importPending" | "importing" | "imported"), _) => QueueState::Importing,
            (_, Some("error")) => QueueState::Failed(Failure::DownloadFailed),
            _ => match self.status.as_deref() {
                Some("downloading") => {
                    #[expect(clippy::cast_precision_loss, reason = "a fraction, shown as a percentage")]
                    let done = match (size, left) {
                        (Some(size), Some(left)) if size > 0 => (1.0 - left as f64 / size as f64).clamp(0.0, 1.0),
                        _ => 0.0,
                    };
                    QueueState::Downloading { done }
                }
                Some("completed") => QueueState::Importing,
                Some("failed") => QueueState::Failed(Failure::DownloadFailed),
                _ => QueueState::Waiting,
            },
        };
        Some(Queued {
            title,
            episode: self.episode.map(|e| (e.season_number, e.episode_number)),
            state,
            size,
            left,
            done_at: millis(self.estimated_completion_time.as_deref()),
            download: self.download_id.map(|d| bounded(&d, 200)),
        })
    }
}

impl WireEvent {
    fn read(self) -> Option<Event> {
        let title = self.movie_id.or(self.series_id).filter(|id| *id > 0)?;
        let kind = match self.event_type.as_deref()? {
            "grabbed" => EventKind::Grabbed,
            "downloadFolderImported" | "movieFolderImported" | "seriesFolderImported" => EventKind::Imported,
            "downloadFailed" => EventKind::Failed,
            "downloadIgnored" => EventKind::Ignored,
            "movieFileDeleted" | "episodeFileDeleted" => EventKind::FileDeleted,
            _ => return None,
        };
        Some(Event {
            title,
            episode: self.episode.map(|e| (e.season_number, e.episode_number)),
            kind,
            at: millis(self.date.as_deref())?,
            download: self.download_id.map(|d| bounded(&d, 200)),
        })
    }
}

impl WireCommand {
    /// Neither finished nor given up.
    fn is_running(&self) -> bool {
        matches!(self.status.as_deref(), Some("queued" | "started"))
    }

    fn read(self) -> Vec<Searching> {
        if !self.is_running() {
            return Vec::new();
        }
        let body = self.body.unwrap_or_default();
        match self.name.as_deref() {
            Some("MissingMoviesSearch" | "MissingEpisodeSearch") => vec![Searching::All],
            Some("MoviesSearch") => body.movie_ids.into_iter().map(Searching::Title).collect(),
            Some("SeriesSearch") => body.series_id.map(Searching::Title).into_iter().collect(),
            Some("SeasonSearch") => match (body.series_id, body.season_number) {
                (Some(series), Some(season)) => vec![Searching::Season(series, season)],
                _ => Vec::new(),
            },
            Some("EpisodeSearch") if !body.episode_ids.is_empty() => vec![Searching::Episodes(body.episode_ids)],
            _ => Vec::new(),
        }
    }
}

impl Client {
    /// The connection's outside client: its clock, for what's still to
    /// air.
    pub fn http(&self) -> &OutsideClient {
        &self.http
    }

    fn url(&self, path: &[&str], query: &[(&str, &str)]) -> Result<Url, FulfillerError> {
        let mut url = self.base.clone();
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|()| FulfillerError::Unavailable(format!("{}'s address", self.app.name())))?;
            segments.pop_if_empty();
            segments.extend(["api", "v3"]);
            segments.extend(path);
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    /// Sends a call to the API at `path` (its segments, after `api/v3`),
    /// and reads the answer; a 404 is [`FulfillerError::NotFound`].
    async fn call(
        &self,
        method: Method,
        path: &[&str],
        query: &[(&str, &str)],
        body: Option<&Value>,
        at_most: usize,
    ) -> Result<Vec<u8>, FulfillerError> {
        let mut call = Call::new(method, self.url(path, query)?).timeout(CALL_TIMEOUT).at_most(at_most);
        call.headers.insert(HeaderName::from_static("x-api-key"), self.key.clone());
        if let Some(body) = body {
            call.headers.insert(reqwest::header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
            call.body = Some(serde_json::to_vec(body).map_err(|err| FulfillerError::Malformed(err.to_string()))?);
        }
        let answer = self.http.send(call).await.map_err(|err| match err {
            OutsideError::TooLarge { .. } => FulfillerError::Malformed("the answer is too large".into()),
            err => FulfillerError::Unavailable(err.to_string()),
        })?;
        let name = self.app.name();
        match answer.status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(FulfillerError::Refused),
            status if status.is_success() => Ok(answer.body),
            StatusCode::NOT_FOUND => Err(FulfillerError::NotFound),
            StatusCode::REQUEST_TIMEOUT | StatusCode::TOO_MANY_REQUESTS => {
                Err(FulfillerError::Failing(format!("{name} answered {}", answer.status.as_u16())))
            }
            // Its validation (a folder or profile gone, a title it won't
            // take) and conflicts: of this request, not the connection.
            status if status.is_client_error() => {
                let said = String::from_utf8_lossy(&answer.body[..answer.body.len().min(500)]).into_owned();
                Err(FulfillerError::Rejected(format!("{name} answered {}: {said}", status.as_u16())))
            }
            // A proxy's, for a service behind it that doesn't answer.
            StatusCode::BAD_GATEWAY | StatusCode::GATEWAY_TIMEOUT => {
                Err(FulfillerError::Unavailable(format!("a proxy answered {}", answer.status.as_u16())))
            }
            status => Err(FulfillerError::Failing(format!("{name} answered {}", status.as_u16()))),
        }
    }

    /// GETs `path` and reads its JSON, of up to `at_most` bytes.
    pub async fn get<T: DeserializeOwned>(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        at_most: usize,
    ) -> Result<T, FulfillerError> {
        let body = self.call(Method::GET, path, query, None, at_most).await?;
        read(&body, path)
    }

    /// Sends `body` to `path` with `method` (`POST`, `PUT`), and reads
    /// the JSON answered.
    pub async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &[&str],
        body: &Value,
    ) -> Result<T, FulfillerError> {
        let answer = self.call(method, path, &[], Some(body), ANSWER_AT_MOST).await?;
        read(&answer, path)
    }

    /// Sends `body` to `path` with `method`, whatever is answered.
    pub async fn send_only(&self, method: Method, path: &[&str], body: &Value) -> Result<(), FulfillerError> {
        self.call(method, path, &[], Some(body), ANSWER_AT_MOST).await.map(drop)
    }

    /// DELETEs `path`.
    pub async fn delete(&self, path: &[&str], query: &[(&str, &str)]) -> Result<(), FulfillerError> {
        self.call(Method::DELETE, path, query, None, ANSWER_AT_MOST).await.map(drop)
    }

    pub async fn status(&self) -> Result<Status, FulfillerError> {
        self.get(&["system", "status"], &[], ANSWER_AT_MOST).await
    }

    pub async fn root_folders(&self) -> Result<Vec<RootFolder>, FulfillerError> {
        let folders: Vec<WireFolder> = self.get(&["rootfolder"], &[], ANSWER_AT_MOST).await?;
        Ok(folders
            .into_iter()
            .filter(|f| !f.path.trim().is_empty())
            .map(|f| RootFolder {
                path: bounded(&f.path, TEXT_AT_MOST),
                accessible: f.accessible,
                free_bytes: f.free_space.and_then(|b| u64::try_from(b).ok()),
            })
            .collect())
    }

    pub async fn quality_profiles(&self) -> Result<Vec<QualityProfile>, FulfillerError> {
        let profiles: Vec<WireProfile> = self.get(&["qualityprofile"], &[], ANSWER_AT_MOST).await?;
        Ok(profiles.into_iter().map(|p| QualityProfile { id: p.id, name: bounded(&p.name, TEXT_AT_MOST) }).collect())
    }

    /// Sonarr 3's language profiles: a series added there needs one.
    pub async fn language_profiles(&self) -> Result<Vec<QualityProfile>, FulfillerError> {
        let profiles: Vec<WireProfile> = self.get(&["languageprofile"], &[], ANSWER_AT_MOST).await?;
        Ok(profiles.into_iter().map(|p| QualityProfile { id: p.id, name: bounded(&p.name, TEXT_AT_MOST) }).collect())
    }

    /// How many errors the service reports of itself.
    async fn issues(&self) -> Result<usize, FulfillerError> {
        let issues: Vec<WireIssue> = self.get(&["health"], &[], ANSWER_AT_MOST).await?;
        Ok(issues.iter().filter(|i| i.kind.as_deref() == Some("error")).count())
    }

    /// The downloads in its queue.
    pub async fn queue(&self) -> Result<Vec<Queued>, FulfillerError> {
        let size = QUEUE_AT_MOST.to_string();
        let include = self.app.include();
        let query = [("page", "1"), ("pageSize", size.as_str()), include];
        let queue: WireQueue = self.get(&["queue"], &query, TITLES_ANSWER_AT_MOST).await?;
        Ok(queue.records.into_iter().take(QUEUE_AT_MOST).filter_map(WireQueued::read).collect())
    }

    /// What happened since `since` (milliseconds since 1970), oldest first:
    /// the history read a page at a time, newest first, until a page
    /// reaches back past `since`, or [`HISTORY_AT_MOST`] events are read.
    /// One answer for a long window can take longer than the service gives
    /// it, every time; pages don't. Past the most, the newest are kept.
    pub async fn history(&self, since: i64) -> Result<Vec<Event>, FulfillerError> {
        let size = HISTORY_PAGE.to_string();
        let mut events: Vec<Event> = Vec::new();
        for page in 1..=HISTORY_AT_MOST.div_ceil(HISTORY_PAGE) {
            let number = page.to_string();
            let query = [
                ("page", number.as_str()),
                ("pageSize", size.as_str()),
                ("sortKey", "date"),
                ("sortDirection", "descending"),
                self.app.include(),
            ];
            let read: WireHistory = self.get(&["history"], &query, TITLES_ANSWER_AT_MOST).await?;
            let count = read.records.len();
            // Events the service can't date are left out; dated ones count
            // toward reaching back.
            let mut reached = false;
            for event in read.records.into_iter().filter_map(WireEvent::read) {
                if event.at < since {
                    reached = true;
                } else {
                    events.push(event);
                }
            }
            let listed =
                read.total_records.is_some_and(|total| u64::try_from(page * HISTORY_PAGE).is_ok_and(|n| n >= total));
            if reached || count < HISTORY_PAGE || listed || events.len() >= HISTORY_AT_MOST {
                break;
            }
        }
        events.sort_by_key(|e| e.at);
        let past = events.len().saturating_sub(HISTORY_AT_MOST);
        events.drain(..past);
        Ok(events)
    }

    /// Queues a command: `{ "name": "MoviesSearch", "movieIds": [1] }`.
    pub async fn command(&self, body: &Value) -> Result<(), FulfillerError> {
        self.send_only(Method::POST, &["command"], body).await
    }

    /// Queues a command, to follow with [`Self::running`]: its id.
    pub async fn command_id(&self, body: &Value) -> Result<CommandId, FulfillerError> {
        let queued: WireCommand = self.send(Method::POST, &["command"], body).await?;
        queued.id.ok_or_else(|| FulfillerError::Malformed("command".into()))
    }

    /// Whether a command is queued or running: not one it has forgotten.
    pub async fn running(&self, command: CommandId) -> Result<bool, FulfillerError> {
        match self.get::<WireCommand>(&["command", &command.to_string()], &[], ANSWER_AT_MOST).await {
            Ok(command) => Ok(command.is_running()),
            Err(FulfillerError::NotFound) => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// The searches it has queued or is running.
    pub async fn searching(&self) -> Result<Vec<Searching>, FulfillerError> {
        let commands: Vec<WireCommand> = self.get(&["command"], &[], ANSWER_AT_MOST).await?;
        Ok(commands.into_iter().flat_map(WireCommand::read).collect())
    }
}

fn read<T: DeserializeOwned>(body: &[u8], path: &[&str]) -> Result<T, FulfillerError> {
    serde_json::from_slice(body).map_err(|err| FulfillerError::Malformed(format!("{}: {err}", path.join("/"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_keeps_its_url_base_and_never_a_sign_in() {
        assert_eq!(base("http://nas:7878").unwrap().as_str(), "http://nas:7878/");
        assert_eq!(base(" http://nas:7878/radarr/ ").unwrap().as_str(), "http://nas:7878/radarr/");
        assert_eq!(base("https://nas/radarr?x=1#y").unwrap().as_str(), "https://nas/radarr/");
        assert_eq!(base("http://user:secret@nas:7878"), None);
        assert_eq!(base("ftp://nas"), None);
        assert_eq!(base("nas:7878"), None);
    }

    #[test]
    fn times_are_read_as_both_services_write_them() {
        assert_eq!(millis(Some("1970-01-01T00:00:01Z")), Some(1000));
        assert_eq!(millis(Some("2026-12-17T10:00:00.5Z")), Some(1_797_501_600_500));
        assert_eq!(millis(Some("0001-01-01T00:00:00Z")), None, ".NET's no date");
        assert_eq!(millis(Some("1969-12-31T23:59:59Z")), Some(-1000), "a film from before 1970");
        assert_eq!(millis(Some("soon")), None);
        assert_eq!(millis(None), None);
    }

    fn queued(json: Value) -> Option<Queued> {
        serde_json::from_value::<WireQueued>(json).unwrap().read()
    }

    #[test]
    fn a_queues_states_are_read_as_progress() {
        let downloading = queued(serde_json::json!({
            "movieId": 3, "status": "downloading", "trackedDownloadStatus": "ok",
            "trackedDownloadState": "downloading", "size": 1000.0, "sizeleft": 250.0, "downloadId": "abc",
        }))
        .unwrap();
        assert_eq!(downloading.title, 3);
        assert_eq!(downloading.state, QueueState::Downloading { done: 0.75 });
        assert_eq!((downloading.size, downloading.left), (Some(1000), Some(250)));
        assert_eq!(downloading.download.as_deref(), Some("abc"));
        let state = |json: Value| queued(json).unwrap().state;
        assert_eq!(state(serde_json::json!({"movieId": 1, "status": "queued"})), QueueState::Waiting);
        assert_eq!(state(serde_json::json!({"movieId": 1, "status": "paused"})), QueueState::Waiting);
        assert_eq!(
            state(serde_json::json!({"movieId": 1, "status": "completed", "trackedDownloadState": "importPending"})),
            QueueState::Importing
        );
        assert_eq!(
            state(serde_json::json!({"movieId": 1, "status": "completed", "trackedDownloadState": "importPending",
                "trackedDownloadStatus": "warning"})),
            QueueState::Failed(Failure::ImportBlocked)
        );
        assert_eq!(
            state(serde_json::json!({"movieId": 1, "status": "failed", "trackedDownloadState": "failedPending"})),
            QueueState::Failed(Failure::DownloadFailed)
        );
        assert_eq!(
            state(serde_json::json!({"movieId": 1, "status": "warning", "trackedDownloadStatus": "error"})),
            QueueState::Failed(Failure::DownloadFailed)
        );
        let episode = queued(serde_json::json!({"seriesId": 2, "episode": {"seasonNumber": 1, "episodeNumber": 4}}));
        assert_eq!(episode.unwrap().episode, Some((1, 4)));
        assert_eq!(queued(serde_json::json!({"status": "downloading"})), None, "of no title");
        assert_eq!(
            queued(serde_json::json!({"movieId": 1, "status": "downloading", "size": -1.0})).unwrap().size,
            None,
            "a size that can't be"
        );
    }

    #[test]
    fn searches_are_read_from_commands_queued_or_running() {
        let commands: Vec<WireCommand> = serde_json::from_value(serde_json::json!([
            {"name": "MoviesSearch", "status": "started", "body": {"movieIds": [1, 2]}},
            {"name": "MoviesSearch", "status": "completed", "body": {"movieIds": [3]}},
            {"name": "SeasonSearch", "status": "queued", "body": {"seriesId": 4, "seasonNumber": 2}},
            {"name": "EpisodeSearch", "status": "queued", "body": {"episodeIds": [7, 8]}},
            {"name": "MissingEpisodeSearch", "status": "queued"},
            {"name": "RefreshMovie", "status": "started", "body": {"movieIds": [9]}},
        ]))
        .unwrap();
        let searching: Vec<Searching> = commands.into_iter().flat_map(WireCommand::read).collect();
        assert_eq!(
            searching,
            vec![
                Searching::Title(1),
                Searching::Title(2),
                Searching::Season(4, 2),
                Searching::Episodes(vec![7, 8]),
                Searching::All,
            ]
        );
    }

    #[test]
    fn history_events_are_read_by_kind() {
        let event = |kind: &str| {
            serde_json::from_value::<WireEvent>(serde_json::json!({
                "movieId": 1, "eventType": kind, "date": "1970-01-01T00:00:02Z", "downloadId": "d",
            }))
            .unwrap()
            .read()
            .map(|e| e.kind)
        };
        assert_eq!(event("grabbed"), Some(EventKind::Grabbed));
        assert_eq!(event("downloadFolderImported"), Some(EventKind::Imported));
        assert_eq!(event("downloadFailed"), Some(EventKind::Failed));
        assert_eq!(event("movieFileDeleted"), Some(EventKind::FileDeleted));
        assert_eq!(event("movieFileRenamed"), None, "nothing to do with progress");
    }
}
