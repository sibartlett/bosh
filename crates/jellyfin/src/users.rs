//! What apps ask before and after signing in: the server's name, id and
//! version; signing in with a name and password (jellyfin.md#signing-in),
//! which makes a Jellyfin token through the server's own checks; and the
//! signed-in user, who is the token's profile (jellyfin.md#profiles-and-users).

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::sync::{MutexGuard, PoisonError};

use accounts::household::{AppSettingsChange, Playing, Subtitles};
use accounts::{AccountsError, AppDevice, Device, Forbid, JellyfinSignedIn, Me, TokenViewer};
use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use catalog::{AudioSetting, SubtitlesShow, TracksWanted};
use serde::{Deserialize, Serialize};

use crate::client::{Body, Q};
use crate::erased::{erased, get, post};
use crate::ids::{hex, parse};
use crate::languages;
use crate::{Caller, Client, Jellyfin, JfError, JfResult, MaybeCaller, PRODUCT, Presented, SERVER_NAME, VERSION};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/system/info/public", get(public_info))
        .route("/system/info", get(info))
        .route("/system/ping", get(ping).post(erased(ping)))
        .route("/system/endpoint", get(endpoint))
        .route("/branding/configuration", get(branding))
        .route("/branding/css", get(css))
        .route("/branding/css.css", get(css))
        .route("/plugins", get(none))
        .route("/packages", get(none))
        .route("/system/configuration/encoding", get(encoding_options))
        .route("/localization/cultures", get(crate::languages::cultures))
        .route("/users/public", get(public_users))
        .route("/users/me", get(me))
        .route("/users", get(users))
        .route("/users/{id}", get(user))
        .route("/sessions/logout", post(logout))
        .route("/displaypreferences/{id}", get(display_preferences).post(erased(save_display_preferences)))
        .merge(own_routes())
}

/// Where a password is checked, closed to other origins
/// ([`Jellyfin::router`]).
pub(crate) fn password_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/users/authenticatebyname", post(authenticate))
        .route("/users/password", post(change_password))
        .route("/users/{id}/password", post(change_password_of))
}

/// The user's picture and settings, in a builder of their own so no one
/// builder grows too large for a small stack.
fn own_routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userimage", get(user_image))
        .route("/users/{id}/images/primary", get(user_image_of))
        .route("/users/configuration", post(configure))
        .route("/users/{id}/configuration", post(configure_user))
}

/// A time as Jellyfin writes them: ISO 8601 in UTC, seven digits of
/// fractions and `Z` (some apps read a date without its zone as none).
pub(crate) use context::time::rfc3339_ticks as iso;

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PublicSystemInfo {
    server_name: String,
    version: &'static str,
    product_name: &'static str,
    operating_system: &'static str,
    id: String,
    startup_wizard_completed: bool,
}

/// The name an administrator gave the server, else Bosh's.
pub(crate) async fn server_name(jellyfin: &Jellyfin) -> String {
    let name = jellyfin.inner.accounts.server_name().await.unwrap_or_else(|err| {
        tracing::warn!("the server's name can't be read: {err}");
        None
    });
    name.unwrap_or_else(|| SERVER_NAME.to_owned())
}

async fn public(jellyfin: &Jellyfin) -> PublicSystemInfo {
    PublicSystemInfo {
        server_name: server_name(jellyfin).await,
        version: VERSION,
        product_name: PRODUCT,
        operating_system: "",
        id: jellyfin.server_id(),
        startup_wizard_completed: true,
    }
}

/// `/System/Info/Public`: what apps check an address with before they sign
/// in. Nothing about the computer, its addresses or its accounts.
async fn public_info(State(jellyfin): State<Jellyfin>) -> Json<PublicSystemInfo> {
    Json(public(&jellyfin).await)
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct SystemInfo {
    #[serde(flatten)]
    public: PublicSystemInfo,
    operating_system_display_name: &'static str,
    has_pending_restart: bool,
    is_shutting_down: bool,
    supports_library_monitor: bool,
    web_socket_port_number: u16,
    can_self_restart: bool,
    can_launch_web_browser: bool,
    has_update_available: bool,
    completed_installations: [(); 0],
    cast_receiver_applications: [CastReceiverApplication; 1],
}

/// Jellyfin's own Google Cast receiver, its stable one: the app's id at
/// Google, which Jellyfin gives users by default. Without one, senders built
/// on jellyfin-web never start Google Cast.
const CAST_RECEIVER: CastReceiverApplication = CastReceiverApplication { id: "F007D354", name: "Stable" };

/// A receiver an app may open on a Google Cast device.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct CastReceiverApplication {
    id: &'static str,
    name: &'static str,
}

/// `/System/Info`, for a signed-in app.
async fn info(
    State(jellyfin): State<Jellyfin>,
    _caller: Caller,
    asked: proxies::Client,
    headers: HeaderMap,
) -> Json<SystemInfo> {
    Json(SystemInfo {
        public: public(&jellyfin).await,
        operating_system_display_name: "",
        has_pending_restart: false,
        is_shutting_down: false,
        supports_library_monitor: true,
        web_socket_port_number: request_port(&headers, &asked),
        can_self_restart: false,
        can_launch_web_browser: false,
        has_update_available: false,
        completed_installations: [],
        cast_receiver_applications: [CAST_RECEIVER],
    })
}

/// The port the app reached the server on: the host's it asked for (a
/// named proxy's forwarded one, else the `Host` header's), else HTTPS's
/// or HTTP's default, as a named proxy says which it used.
fn request_port(headers: &HeaderMap, asked: &proxies::Client) -> u16 {
    let host = match &asked.host {
        Some(host) => host.as_str(),
        None => headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or_default(),
    };
    let port = host.rsplit_once(':').filter(|(name, _)| !name.contains(':') || name.ends_with(']'));
    if let Some(port) = port.and_then(|(_, p)| p.parse().ok()) {
        return port;
    }
    if asked.https { 443 } else { 80 }
}

async fn ping() -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json; charset=utf-8")], Json(PRODUCT))
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Endpoint {
    is_local: bool,
    is_in_network: bool,
}

/// `/System/Endpoint`: apps ask whether they're at home, to choose a
/// quality.
async fn endpoint(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    local: Option<axum::Extension<proxies::LocalAddress>>,
) -> Json<Endpoint> {
    let is_local =
        local.is_some_and(|axum::Extension(proxies::LocalAddress(at))| caller.address == Some(at.ip().to_canonical()));
    let is_in_network = jellyfin.inner.playback.at_home(caller.path_home, caller.address) == Some(true);
    Json(Endpoint { is_local, is_in_network })
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Branding {
    splashscreen_enabled: bool,
}

async fn branding() -> Json<Branding> {
    Json(Branding { splashscreen_enabled: false })
}

async fn css() -> Response {
    ([(header::CONTENT_TYPE, "text/css; charset=utf-8")], "").into_response()
}

/// Lists the server has nothing in (plugins), answered
/// empty so apps that look don't stop there.
async fn none(_caller: Caller) -> Json<[(); 0]> {
    Json([])
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct EncodingOptions {
    enable_fallback_font: bool,
}

/// `/System/Configuration/encoding`: only that there's no fallback font,
/// which jellyfin-web asks before it draws ASS subtitles, and draws none
/// without an answer. The server's other settings aren't given.
async fn encoding_options(_caller: Caller) -> Json<EncodingOptions> {
    Json(EncodingOptions { enable_fallback_font: false })
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UserDto {
    name: String,
    server_id: String,
    id: String,
    has_password: bool,
    has_configured_password: bool,
    has_configured_easy_password: bool,
    enable_auto_login: bool,
    last_login_date: String,
    last_activity_date: String,
    /// The profile's picture's keyed tag ([`crate::ids::Keys::picture_tag`]);
    /// none without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    primary_image_tag: Option<String>,
    configuration: UserConfiguration,
    policy: UserPolicy,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct UserConfiguration {
    /// Whether the file's default audio plays whatever its language: never,
    /// as Bosh looks for the profile's language first.
    play_default_audio_track: bool,
    display_missing_episodes: bool,
    grouped_folders: [(); 0],
    #[serde(flatten)]
    settings: AppSettings,
    display_collections_view: bool,
    enable_local_password: bool,
    /// The libraries in the profile's own order; none when it follows the
    /// shared one.
    ordered_views: Vec<String>,
    latest_items_excludes: [(); 0],
    my_media_excludes: [(); 0],
    hide_played_in_latest: bool,
    remember_audio_selections: bool,
    remember_subtitle_selections: bool,
    cast_receiver_id: &'static str,
}

/// `AudioLanguagePreference` for a work's original language.
const ORIGINAL_LANGUAGE: &str = "OriginalLanguage";

/// Jellyfin's subtitle modes that mean one of Bosh's settings
/// (jellyfin.md#settings-apps-save).
const SUBTITLE_MODES: [(&str, SubtitlesShow, Subtitles); 3] = [
    ("OnlyForced", SubtitlesShow::Off, Subtitles::Off),
    ("Smart", SubtitlesShow::Foreign, Subtitles::Foreign),
    ("Always", SubtitlesShow::Always, Subtitles::Always),
];

/// The settings an app saves that [`AppSettings`] has.
const SETTINGS_SAVED: [&str; 4] =
    ["AudioLanguagePreference", "SubtitleLanguagePreference", "SubtitleMode", "EnableNextEpisodeAutoPlay"];

/// The subtitle mode that leaves it to the file's flags, which Bosh hasn't.
const BY_FLAGS: &str = "Default";

/// How many apps' [`AppSettings`] are remembered. Past it all are
/// forgotten, and what an app sends is compared with what's set alone.
const TOLD_AT_MOST: usize = 4096;

/// The profile's audio and subtitle settings and its autoplay, as
/// Jellyfin's apps have them (jellyfin.md#settings-apps-save).
#[derive(Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AppSettings {
    /// A language by its bibliographic code, the
    /// profile's own where it set none; [`ORIGINAL_LANGUAGE`]; or empty,
    /// "any language", where it isn't known.
    audio_language_preference: String,
    subtitle_language_preference: String,
    subtitle_mode: &'static str,
    enable_next_episode_auto_play: bool,
}

impl AppSettings {
    fn of(wanted: &TracksWanted, playing: Playing) -> Self {
        let told = |tag: Option<&String>| tag.map(|t| languages::code_told(t)).unwrap_or_default();
        let subtitles = wanted.subtitles.as_ref();
        Self {
            audio_language_preference: match &wanted.audio.setting {
                AudioSetting::Original => ORIGINAL_LANGUAGE.to_owned(),
                AudioSetting::Language(tag) => told(Some(tag)),
                AudioSetting::Own => told(wanted.audio.own.as_ref()),
            },
            subtitle_language_preference: told(subtitles.and_then(|s| s.language.as_ref())),
            // Not known: the file's flags choose.
            subtitle_mode: subtitles
                .and_then(|s| SUBTITLE_MODES.iter().find(|(_, show, _)| *show == s.show))
                .map_or(BY_FLAGS, |(name, ..)| *name),
            enable_next_episode_auto_play: playing.autoplay,
        }
    }

    /// `profile`'s, for an app to show: what can't be read is as it is for
    /// what plays then.
    async fn shown(jellyfin: &Jellyfin, profile: uuid::Uuid) -> Self {
        let wanted = jellyfin.inner.catalog.tracks_wanted(profile).await;
        let playing = jellyfin.inner.accounts.playing(profile).await.unwrap_or_else(|err| {
            tracing::warn!(%profile, "the profile's autoplay can't be read: {err}");
            Playing::default()
        });
        Self::of(&wanted, playing)
    }

    /// These as `body`, a `UserConfiguration`, has them: what it leaves out
    /// as it was, and a language or a mode with no equal in Bosh as not known.
    fn sent(&self, body: &Body) -> Self {
        let said = |name: &str, was: &str, read: &dyn Fn(&str) -> Option<String>| match body.get(name) {
            None => was.to_owned(),
            Some(value) => value.as_str().and_then(read).unwrap_or_default(),
        };
        let language = |code: &str| languages::tag_of(code).map(languages::code_told);
        let audio = |code: &str| if code == ORIGINAL_LANGUAGE { Some(code.to_owned()) } else { language(code) };
        Self {
            audio_language_preference: said("AudioLanguagePreference", &self.audio_language_preference, &audio),
            subtitle_language_preference: said(
                "SubtitleLanguagePreference",
                &self.subtitle_language_preference,
                &language,
            ),
            subtitle_mode: body.get("SubtitleMode").map_or(self.subtitle_mode, |mode| {
                let named = |(name, ..): &&(&str, _, _)| mode.as_str().is_some_and(|m| name.eq_ignore_ascii_case(m));
                SUBTITLE_MODES.iter().find(named).map_or(BY_FLAGS, |(name, ..)| *name)
            }),
            enable_next_episode_auto_play: body
                .get("EnableNextEpisodeAutoPlay")
                .and_then(|sent| match sent.as_str() {
                    Some(text) => text.to_ascii_lowercase().parse().ok(),
                    None => sent.as_bool(),
                })
                .unwrap_or(self.enable_next_episode_auto_play),
        }
    }

    /// What these, sent by an app, change: what is neither as the app was
    /// told, which it sends back with any other setting, nor as it is
    /// `now`, where a language set with its region, or the profile's own,
    /// is only a language.
    fn changed(&self, told: &Self, now: &Self) -> AppSettingsChange {
        let chosen = |of: fn(&Self) -> &str| Some(of(self)).filter(|sent| ![of(told), of(now)].contains(sent));
        let mode = chosen(|s| s.subtitle_mode);
        AppSettingsChange {
            audio_language: chosen(|s| &s.audio_language_preference).and_then(|code| match code {
                ORIGINAL_LANGUAGE => Some(accounts::household::ORIGINAL_LANGUAGE.to_owned()),
                _ => languages::tag_of(code).map(str::to_owned),
            }),
            subtitle_language: chosen(|s| &s.subtitle_language_preference)
                .and_then(languages::tag_of)
                .map(str::to_owned),
            subtitles: SUBTITLE_MODES.iter().find(|(name, ..)| Some(*name) == mode).map(|(.., subtitles)| *subtitles),
            autoplay: Some(self.enable_next_episode_auto_play)
                .filter(|sent| ![told, now].map(|had| had.enable_next_episode_auto_play).contains(sent)),
        }
    }
}

impl Jellyfin {
    pub(crate) fn settings_told(&self) -> MutexGuard<'_, HashMap<uuid::Uuid, AppSettings>> {
        self.inner.settings_told.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remembers that `token`'s app has `settings` as the profile's.
    fn tell_settings(&self, token: uuid::Uuid, settings: AppSettings) {
        let mut told = self.settings_told();
        if told.len() >= TOLD_AT_MOST && !told.contains_key(&token) {
            told.clear();
        }
        told.insert(token, settings);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct UserPolicy {
    is_administrator: bool,
    is_hidden: bool,
    enable_collection_management: bool,
    enable_subtitle_management: bool,
    enable_lyric_management: bool,
    is_disabled: bool,
    enable_user_preference_access: bool,
    enable_remote_control_of_other_users: bool,
    enable_shared_device_control: bool,
    enable_remote_access: bool,
    enable_live_tv_management: bool,
    enable_live_tv_access: bool,
    enable_media_playback: bool,
    enable_audio_playback_transcoding: bool,
    enable_video_playback_transcoding: bool,
    enable_playback_remuxing: bool,
    force_remote_source_transcoding: bool,
    enable_content_deletion: bool,
    enable_content_downloading: bool,
    enable_sync_transcoding: bool,
    enable_media_conversion: bool,
    enable_all_devices: bool,
    enable_all_channels: bool,
    enable_all_folders: bool,
    enable_public_sharing: bool,
    invalid_login_attempt_count: i64,
    login_attempts_before_lockout: i64,
    max_active_sessions: i64,
    remote_client_bitrate_limit: i64,
    authentication_provider_id: &'static str,
    password_reset_provider_id: &'static str,
    sync_play_access: &'static str,
}

/// The token's profile as apps read a user, for the token `token`. Nothing
/// administers the server through this API, whatever the profile's role.
/// `live` is whether it watches Live TV, and whether it records;
/// `ordered_views` its libraries ([`ordered_views`]); `settings` how it
/// plays.
fn user_dto(
    jellyfin: &Jellyfin,
    token: uuid::Uuid,
    me: &Me,
    (live, record): (bool, bool),
    (ordered_views, video): (Vec<String>, bool),
    settings: AppSettings,
) -> UserDto {
    let now = iso(jellyfin.inner.context.now_ms());
    let can_join = jellyfin.inner.syncplay.enabled() && video;
    jellyfin.tell_settings(token, settings.clone());
    UserDto {
        name: user_name(me).to_owned(),
        server_id: jellyfin.server_id(),
        id: hex(me.profile),
        has_password: true,
        has_configured_password: true,
        has_configured_easy_password: false,
        enable_auto_login: false,
        last_login_date: now.clone(),
        last_activity_date: now,
        primary_image_tag: me.picture.map(|updated| hex(jellyfin.inner.keys.picture_tag(me.profile, updated, token))),
        configuration: UserConfiguration {
            play_default_audio_track: false,
            display_missing_episodes: false,
            grouped_folders: [],
            settings,
            display_collections_view: false,
            enable_local_password: false,
            ordered_views,
            latest_items_excludes: [],
            my_media_excludes: [],
            hide_played_in_latest: false,
            remember_audio_selections: true,
            remember_subtitle_selections: true,
            cast_receiver_id: CAST_RECEIVER.id,
        },
        policy: UserPolicy {
            is_administrator: false,
            is_hidden: true,
            enable_collection_management: false,
            enable_subtitle_management: false,
            enable_lyric_management: false,
            is_disabled: false,
            enable_user_preference_access: true,
            enable_remote_control_of_other_users: false,
            enable_shared_device_control: false,
            enable_remote_access: true,
            enable_live_tv_management: live && record,
            enable_live_tv_access: live,
            enable_media_playback: true,
            enable_audio_playback_transcoding: true,
            enable_video_playback_transcoding: true,
            enable_playback_remuxing: true,
            force_remote_source_transcoding: false,
            enable_content_deletion: false,
            enable_content_downloading: true,
            enable_sync_transcoding: false,
            enable_media_conversion: false,
            enable_all_devices: true,
            enable_all_channels: false,
            enable_all_folders: true,
            enable_public_sharing: false,
            invalid_login_attempt_count: 0,
            login_attempts_before_lockout: -1,
            max_active_sessions: 0,
            remote_client_bitrate_limit: 0,
            authentication_provider_id: "Jellyfin.Server.Implementations.Users.DefaultAuthenticationProvider",
            password_reset_provider_id: "Jellyfin.Server.Implementations.Users.DefaultPasswordResetProvider",
            sync_play_access: if can_join { "JoinGroups" } else { "None" },
        },
    }
}

/// A profile's name as Jellyfin's apps and tools take a user's: the name
/// it signs in with, which Jellyfin's `UserDto.Name` is. Tools that import
/// users (LatestArr) take it as the username. The main profile's is its
/// account's sign-in name; another profile, which signs in by Quick Connect
/// or an app password, keeps its own name.
pub(crate) fn user_name(me: &Me) -> &str {
    if me.main { &me.account_name } else { &me.profile_name }
}

/// Who the caller's token is for.
pub(crate) async fn me_of(jellyfin: &Jellyfin, token: &TokenViewer) -> JfResult<Me> {
    jellyfin.inner.accounts.me(token.account, token.profile).await?.ok_or(JfError::Unauthorized)
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct SessionInfo {
    id: String,
    user_id: String,
    user_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    client: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    application_version: Option<String>,
    last_activity_date: String,
    last_playback_check_in: String,
    is_active: bool,
    supports_media_control: bool,
    supports_remote_control: bool,
    has_custom_device_name: bool,
    server_id: String,
    playable_media_types: [&'static str; 1],
    supported_commands: [(); 0],
    now_playing_queue: [(); 0],
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct AuthenticationResult {
    user: UserDto,
    session_info: SessionInfo,
    access_token: String,
    server_id: String,
}

/// The device a password is checked from, for the sign-in limits: its
/// user agent, and its address as [`proxies::Client`] says.
pub(crate) struct SignInFrom(Device);

impl<S: Send + Sync> FromRequestParts<S> for SignInFrom {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let client = proxies::Client::of_request(&parts.extensions);
        let user_agent = parts.headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default();
        Ok(Self(Device {
            user_agent: user_agent.into(),
            address: client.address,
            address_outside: client.address_outside,
            path_home: client.path_home,
        }))
    }
}

/// `POST /Users/AuthenticateByName {"Username", "Pw"}`: a Jellyfin token
/// for the account's main profile, through the server's own sign-in
/// checks; or, with one of the account's app passwords as `Pw`, for the
/// profile it was made for (accounts.md#apps-and-tools: Home Assistant,
/// which sends `username` in lower case, as any key here may be). The
/// account's own password is refused, once found right, while password
/// sign-in is off, and where the account has two-step sign-in (or must set
/// it up): the message says to use Quick Connect. The body must be JSON, as
/// Jellyfin's is: another site's page
/// can't send JSON here without asking first, and its wrong passwords would
/// count against the account's limits.
async fn authenticate(
    State(jellyfin): State<Jellyfin>,
    SignInFrom(device): SignInFrom,
    headers: HeaderMap,
    body: Body,
) -> JfResult<Response> {
    if !is_json(&headers) {
        return Err(JfError::BadRequest("jellyfin.notJson"));
    }
    let client = Client::of(&headers);
    let name = body.str("Username").unwrap_or_default();
    // `Pw`; older apps sent `Password`.
    let password = body.str("Pw").or(body.str("Password")).unwrap_or_default();
    let app = AppDevice {
        app: client.app.clone().unwrap_or_default(),
        device: client.device.clone().unwrap_or_default(),
        device_id: client.device_id.clone().unwrap_or_default(),
        version: client.version.clone().unwrap_or_default(),
    };
    let signed_in = match jellyfin.inner.accounts.jellyfin_sign_in(name, password, &app, &device).await {
        Ok(signed_in) => signed_in,
        Err(
            AccountsError::WrongNameOrPassword
            | AccountsError::Invalid { .. }
            | AccountsError::Forbidden(Forbid::PasswordChangeNeeded),
        ) => return Err(JfError::Unauthorized),
        // Password sign-in is off: no password but an app password is
        // checked, so apps use Quick Connect (or an app password).
        Err(AccountsError::Forbidden(Forbid::PasswordSignInOff)) => {
            return Err(JfError::UnauthorizedWhy("jellyfin.passwordSignInOff"));
        }
        Err(AccountsError::Forbidden(Forbid::UseQuickConnect)) => {
            return Err(JfError::UnauthorizedWhy("jellyfin.twoStepUseQuickConnect"));
        }
        Err(AccountsError::Forbidden(Forbid::TwoStepRequiredUseQuickConnect)) => {
            return Err(JfError::UnauthorizedWhy("jellyfin.twoStepRequiredUseQuickConnect"));
        }
        Err(AccountsError::TooManyAttempts { retry_after }) => {
            return Err(JfError::TooMany(accounts::whole_seconds(retry_after)));
        }
        Err(AccountsError::Hash(_)) => {
            return Err(JfError::Unavailable("jellyfin.busy".into()));
        }
        Err(err) => return Err(err.into()),
    };
    jellyfin.app_signed_in(signed_in.id);
    Ok(signed_in_answer(&jellyfin, client, &signed_in).await.into_response())
}

/// A sign-in's answer, by a password or Quick Connect: the user, the
/// session as the app named itself, and the token.
pub(crate) async fn signed_in_answer(
    jellyfin: &Jellyfin,
    client: Client,
    signed_in: &JellyfinSignedIn,
) -> Json<AuthenticationResult> {
    let me = &signed_in.me;
    // Trouble reading these, logged where it's found, doesn't stop a sign-in.
    let (live, views) = match jellyfin.effective(me.profile, me.role.is_admin()).await {
        Ok(limits) => (
            crate::live_tv::watches_live(jellyfin, me.profile, me.role.is_admin(), &limits).await,
            ordered_views(jellyfin, me.profile, &limits.access).await.unwrap_or_default(),
        ),
        Err(_) => ((false, false), Default::default()),
    };
    let settings = AppSettings::shown(jellyfin, me.profile).await;
    let user = user_dto(jellyfin, signed_in.id, me, live, views, settings);
    let now = iso(jellyfin.inner.context.now_ms());
    let session_info = SessionInfo {
        id: hex(jellyfin.inner.keys.app_target(signed_in.me.account, signed_in.id)),
        user_id: user.id.clone(),
        user_name: user.name.clone(),
        client: client.app,
        device_id: client.device_id,
        device_name: client.device,
        application_version: client.version,
        last_activity_date: now.clone(),
        last_playback_check_in: now,
        is_active: true,
        supports_media_control: false,
        supports_remote_control: false,
        has_custom_device_name: false,
        server_id: jellyfin.server_id(),
        playable_media_types: ["Video"],
        supported_commands: [],
        now_playing_queue: [],
    };
    Json(AuthenticationResult {
        user,
        session_info,
        access_token: signed_in.token.expose().to_owned(),
        server_id: jellyfin.server_id(),
    })
}

/// Whether the request's body is said to be JSON (`application/json`,
/// `text/json`, `application/…+json`).
pub(crate) fn is_json(headers: &HeaderMap) -> bool {
    let Some(kind) = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) else { return false };
    let kind = kind.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    kind == "application/json" || kind == "text/json" || (kind.starts_with("application/") && kind.ends_with("+json"))
}

async fn me(State(jellyfin): State<Jellyfin>, caller: Caller) -> JfResult<Json<UserDto>> {
    Ok(Json(caller_dto(&jellyfin, &caller).await?))
}

/// The caller's profile, as [`user_dto`] gives it.
async fn caller_dto(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<UserDto> {
    let me = me_of(jellyfin, &caller.token).await?;
    let live = live_access(jellyfin, caller).await;
    let views = ordered_views(jellyfin, caller.token.profile, &caller.limits.access).await?;
    let settings = AppSettings::shown(jellyfin, caller.token.profile).await;
    Ok(user_dto(jellyfin, caller.token.id, &me, live, views, settings))
}

/// The ids of the libraries the profile sees, in the order of its own;
/// none when it follows the shared one, so an app that sends back what it
/// read doesn't make that the profile's own.
async fn ordered_views(
    jellyfin: &Jellyfin,
    profile: uuid::Uuid,
    access: &catalog::Access,
) -> JfResult<(Vec<String>, bool)> {
    let libraries = crate::items::libraries_in_order(jellyfin, profile, access).await?;
    if !libraries.iter().any(|l| l.placed) {
        return Ok((Vec::new(), !libraries.is_empty()));
    }
    Ok((libraries.iter().map(|l| hex(l.library.id)).collect(), true))
}

/// Whether the caller's profile has Live TV here (it watches it, and is
/// listed a channel), and whether it records, for its policy.
async fn live_access(jellyfin: &Jellyfin, caller: &Caller) -> (bool, bool) {
    let record = crate::live_tv::has_tuning(jellyfin)
        && crate::recordings::may_record(jellyfin, caller.token.role.is_admin(), &caller.limits);
    (crate::live_tv::has_live(jellyfin, caller).await.unwrap_or(false), record)
}

/// `/Users`: the token's profile alone.
async fn users(State(jellyfin): State<Jellyfin>, caller: Caller) -> JfResult<Json<[UserDto; 1]>> {
    Ok(Json([caller_dto(&jellyfin, &caller).await?]))
}

/// `/Users/Public`: no one. Profiles on the sign-in screen come with phase
/// 1c, off by default.
async fn public_users() -> Json<[(); 0]> {
    Json([])
}

/// `/Users/{id}`: only the token's own profile.
async fn user(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>) -> JfResult<Json<UserDto>> {
    if parse(&id) != Some(caller.token.profile) {
        return Err(JfError::NotFound);
    }
    Ok(Json(caller_dto(&jellyfin, &caller).await?))
}

/// `POST /Users/Configuration?userId=`: the settings apps keep for a user,
/// of which the order of the libraries (`OrderedViews`), the audio and
/// subtitle languages, when subtitles show and whether the next episode
/// plays are saved, as the profile's own (jellyfin.md#settings-apps-save).
/// Apps send every setting back each time, so one that has no place here is
/// taken and dropped, and one sent back as the app last read or sent it
/// changes nothing.
async fn configure(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q, body: Body) -> JfResult<StatusCode> {
    if let Some(user) = q.get("userId") {
        crate::items::check_user(&caller, user)?;
    }
    if SETTINGS_SAVED.iter().any(|name| body.get(name).is_some()) {
        // Settings that can't be read aren't written over.
        let wanted = jellyfin.inner.catalog.read_tracks_wanted(caller.token.profile).await?;
        let now = AppSettings::of(&wanted, jellyfin.inner.accounts.playing(caller.token.profile).await?);
        // Some apps send back what they read as they started, with a
        // setting changed in Bosh since as it was.
        let told = jellyfin.settings_told().get(&caller.token.id).cloned().unwrap_or_else(|| now.clone());
        let sent = told.sent(&body);
        let change = sent.changed(&told, &now);
        if change != AppSettingsChange::default() {
            jellyfin.inner.accounts.jellyfin_change_settings(&caller.token, change).await?;
        }
        jellyfin.tell_settings(caller.token.id, sent);
    }
    let views = body.get("OrderedViews").and_then(serde_json::Value::as_array);
    // The Collections view and the like, no libraries, are passed over.
    let named: Vec<uuid::Uuid> = views.into_iter().flatten().filter_map(|id| parse(id.as_str()?)).collect();
    jellyfin.inner.catalog.reorder_profile_libraries(caller.token.profile, &caller.limits.access, &named).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /Users/{id}/Configuration`, as jellyfin-web sends it.
async fn configure_user(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
    body: Body,
) -> JfResult<StatusCode> {
    crate::items::check_user(&caller, &id)?;
    configure(State(jellyfin), caller, q, body).await
}

/// `POST /Sessions/Logout`: the token it was sent with ends, though its
/// account is disabled or holds for its password, where it can do nothing
/// else.
async fn logout(State(jellyfin): State<Jellyfin>, Presented(token): Presented) -> JfResult<StatusCode> {
    let id = jellyfin.inner.accounts.sign_out_jellyfin_token(&token).await?.ok_or(JfError::Unauthorized)?;
    // No longer a target now; its socket closes at its next check.
    jellyfin.forget_app(id);
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /Users/Password?userId= {"CurrentPw", "NewPw"}`: changes the
/// password, from the account's main profile, with the current one
/// ([`accounts::Accounts::jellyfin_change_password`]). A profile is a
/// Jellyfin user and the password is its account's, so another profile is
/// refused. Everything else signed in to the account ends; this token
/// stays.
async fn change_password(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    SignInFrom(device): SignInFrom,
    q: Q,
    headers: HeaderMap,
    body: Body,
) -> JfResult<StatusCode> {
    if let Some(user) = q.get("userId")
        && parse(user) != Some(caller.token.profile)
    {
        return Err(JfError::NotFound);
    }
    password_changed(&jellyfin, &caller, &device, &headers, &body).await
}

/// `POST /Users/{id}/Password`, as older apps send it.
async fn change_password_of(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    SignInFrom(device): SignInFrom,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Body,
) -> JfResult<StatusCode> {
    if parse(&id) != Some(caller.token.profile) {
        return Err(JfError::NotFound);
    }
    password_changed(&jellyfin, &caller, &device, &headers, &body).await
}

async fn password_changed(
    jellyfin: &Jellyfin,
    caller: &Caller,
    device: &Device,
    headers: &HeaderMap,
    body: &Body,
) -> JfResult<StatusCode> {
    if !is_json(headers) {
        return Err(JfError::BadRequest("jellyfin.notJson"));
    }
    // Resetting someone's password is an administrator's, in the web client.
    if body.get("ResetPassword").and_then(serde_json::Value::as_bool) == Some(true) {
        return Err(JfError::Forbidden);
    }
    let current = body.str("CurrentPw").or(body.str("CurrentPassword")).unwrap_or_default();
    let new = body.str("NewPw").unwrap_or_default();
    match jellyfin.inner.accounts.jellyfin_change_password(&caller.token, current, new, device).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(AccountsError::Forbidden(Forbid::MainProfileOnly)) => {
            Err(JfError::ForbiddenWhy("jellyfin.mainProfileOnly"))
        }
        Err(AccountsError::Forbidden(Forbid::SecondStepInWebClient)) => {
            Err(JfError::ForbiddenWhy("jellyfin.secondStepInWebClient"))
        }
        Err(AccountsError::WrongPassword | AccountsError::WrongNameOrPassword) => Err(JfError::Forbidden),
        Err(AccountsError::Invalid { why: accounts::Refused::Password(weak), .. }) => {
            Err(JfError::BadRequestWhy(weak_words(weak)))
        }
        Err(AccountsError::TooManyAttempts { retry_after }) => {
            Err(JfError::TooMany(accounts::whole_seconds(retry_after)))
        }
        Err(AccountsError::Hash(_)) => Err(JfError::Unavailable("jellyfin.busy".into())),
        Err(err) => Err(err.into()),
    }
}

/// Why a new password can't be used, in the web client's words.
fn weak_words(weak: accounts::WeakPassword) -> i18n::Text {
    match weak {
        accounts::WeakPassword::TooShort => {
            i18n::Text::new("auth.passwordTooShort").with("least", accounts::PASSWORD_AT_LEAST)
        }
        accounts::WeakPassword::TooLong => {
            i18n::Text::new("auth.passwordTooLong").with("most", accounts::PASSWORD_AT_MOST)
        }
        accounts::WeakPassword::IsTheName => i18n::Text::new("auth.passwordIsTheName"),
        accounts::WeakPassword::Common => i18n::Text::new("auth.passwordCommon"),
    }
}

/// `/UserImage?userId=&tag=`: a profile's picture. With a token, any of
/// its account's profiles'. Apps' image loaders send no token (Swiftfin's
/// doesn't), so without one it loads with its tag, which is keyed for the
/// token it was given to ([`crate::ids::Keys::picture_tag`]), and works
/// only while that token does.
async fn user_image(
    State(jellyfin): State<Jellyfin>,
    MaybeCaller(caller): MaybeCaller,
    headers: HeaderMap,
    q: Q,
) -> JfResult<Response> {
    let profile = match (q.get("userId"), &caller) {
        (Some(id), _) => parse(id),
        (None, Some(caller)) => Some(caller.token.profile),
        (None, None) => None,
    };
    picture_of(&jellyfin, caller.as_ref(), profile.ok_or(JfError::NotFound)?, &q, &headers).await
}

/// `/Users/{id}/Images/Primary`, as older apps ask.
async fn user_image_of(
    State(jellyfin): State<Jellyfin>,
    MaybeCaller(caller): MaybeCaller,
    headers: HeaderMap,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Response> {
    picture_of(&jellyfin, caller.as_ref(), parse(&id).ok_or(JfError::NotFound)?, &q, &headers).await
}

async fn picture_of(
    jellyfin: &Jellyfin,
    caller: Option<&Caller>,
    profile: uuid::Uuid,
    q: &Q,
    headers: &HeaderMap,
) -> JfResult<Response> {
    let tag = q.get("tag");
    let accounts = &jellyfin.inner.accounts;
    let picture = accounts.jellyfin_picture(None, profile).await?.ok_or(JfError::NotFound)?;
    // The tag given to one of the profile's tokens still good: one whose
    // token ended opens nothing.
    let tagged =
        match tag {
            Some(tag) => accounts.jellyfin_tokens_of(profile).await?.into_iter().any(|token| {
                crate::ids::same(tag, &hex(jellyfin.inner.keys.picture_tag(profile, picture.updated, token)))
            }),
            None => false,
        };
    // What the picture is, whoever asks: its ETag and cached copies.
    let expected = hex(jellyfin.inner.keys.picture_tag(profile, picture.updated, uuid::Uuid::nil()));
    // Without its tag, only to a token of its account.
    let mine = match caller {
        Some(caller) if !tagged => accounts.jellyfin_picture(Some(caller.token.account), profile).await?.is_some(),
        _ => false,
    };
    if !tagged && !mine {
        return Err(JfError::NotFound);
    }
    // At the size asked for, as a work's pictures are.
    let asked = crate::pictures::Asked { ask: crate::pictures::ask(q), source: &expected, tagged, headers };
    if let Some(unchanged) = asked.unchanged() {
        return Ok(unchanged);
    }
    let made = match jellyfin.inner.blobs.as_ref().map(metadata::Blobs::resizer) {
        Some(resizer) => resizer.bytes(picture.bytes, &asked.ask).await.map_err(|err| {
            tracing::error!(%profile, "a profile's picture can't be made: {err}");
            JfError::Internal
        })?,
        None => metadata::Made { bytes: picture.bytes, format: None, variant: None },
    };
    Ok(asked.served_as(made, picture.content_type))
}

const INVALID_DISPLAY: JfError = JfError::BadRequest("jellyfin.invalidDisplayPreferences");

/// Use the original path segment, since the router lowercases it. Never
/// shorten a key or let a repeated or empty client select a different set.
struct DisplayKey {
    token: TokenViewer,
    id: String,
    client: String,
}

impl FromRequestParts<Jellyfin> for DisplayKey {
    type Rejection = JfError;

    async fn from_request_parts(parts: &mut Parts, jellyfin: &Jellyfin) -> JfResult<Self> {
        let caller = Caller::from_request_parts(parts, jellyfin).await?;
        let id = parts.extensions.get::<crate::AsAsked>().and_then(|asked| asked.part(1)).ok_or(INVALID_DISPLAY)?;
        let pairs = axum::extract::Query::<Vec<(String, String)>>::try_from_uri(&parts.uri)
            .map_err(|_| JfError::BadRequest("jellyfin.unreadableQuery"))?
            .0;
        if pairs.len() > 100 || pairs.iter().any(|(k, v)| k.len() + v.len() > 66_000) {
            return Err(JfError::BadRequest("jellyfin.tooManyParameters"));
        }
        let mut client = None;
        for (key, value) in pairs {
            if key.eq_ignore_ascii_case("userId") {
                crate::items::check_user(&caller, &value)?;
            } else if key.eq_ignore_ascii_case("client") && client.replace(value).is_some() {
                return Err(INVALID_DISPLAY);
            }
        }
        let client = client.unwrap_or_else(|| "emby".to_owned());
        // Both decoders replace malformed UTF-8 with the replacement character.
        for key in [&id, &client] {
            if key.trim().is_empty()
                || key.chars().count() > 64
                || key.contains('\u{fffd}')
                || key.contains(char::is_control)
            {
                return Err(INVALID_DISPLAY);
            }
        }
        Ok(Self { token: caller.token, id, client })
    }
}

/// App data only. Even Home sections in CustomPrefs have no effect on
/// Bosh's Home rows, library order or visibility.
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "PascalCase")]
struct DisplaySettings {
    sort_by: String,
    sort_order: String,
    custom_prefs: BTreeMap<String, Option<String>>,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self { sort_by: "SortName".into(), sort_order: "Ascending".into(), custom_prefs: BTreeMap::new() }
    }
}

impl DisplaySettings {
    fn read(body: BTreeMap<String, serde_json::Value>) -> JfResult<Self> {
        // Only DTO field names are case-insensitive. Preserve custom keys exactly.
        let mut fields = serde_json::Map::new();
        for (key, value) in body {
            if let Some(name) = ["SortBy", "SortOrder", "CustomPrefs"].into_iter().find(|n| key.eq_ignore_ascii_case(n))
                && fields.insert(name.to_owned(), value).is_some()
            {
                return Err(INVALID_DISPLAY);
            }
        }
        let mut settings: Self = serde_json::from_value(fields.into()).map_err(|_| INVALID_DISPLAY)?;
        let valid_name = |name: &str| !name.trim().is_empty() && name.len() <= 128 && !name.contains(char::is_control);
        if !valid_name(&settings.sort_by)
            || settings.custom_prefs.len() > 128
            || settings
                .custom_prefs
                .iter()
                .any(|(key, value)| !valid_name(key) || value.as_ref().is_some_and(|v| v.len() > 4096))
        {
            return Err(INVALID_DISPLAY);
        }
        settings.sort_order = ["Ascending", "Descending"]
            .into_iter()
            .find(|order| settings.sort_order.eq_ignore_ascii_case(order))
            .ok_or(INVALID_DISPLAY)?
            .to_owned();
        Ok(settings)
    }

    fn into_storage(self) -> JfResult<Option<String>> {
        if self == Self::default() {
            return Ok(None);
        }
        let stored = serde_json::to_string(&self).map_err(|_| JfError::Internal)?;
        if stored.len() > 32 * 1024 {
            return Err(INVALID_DISPLAY);
        }
        Ok(Some(stored))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct DisplayPreferences {
    id: String,
    #[serde(flatten)]
    settings: DisplaySettings,
    remember_indexing: bool,
    primary_image_height: i64,
    primary_image_width: i64,
    scroll_direction: &'static str,
    show_backdrop: bool,
    remember_sorting: bool,
    show_sidebar: bool,
    client: String,
}

async fn display_preferences(State(jellyfin): State<Jellyfin>, key: DisplayKey) -> JfResult<Json<DisplayPreferences>> {
    let stored = jellyfin.inner.accounts.jellyfin_preferences(&key.token, &key.client, &key.id).await?;
    let settings =
        stored.as_deref().map(serde_json::from_str).transpose().map_err(|_| JfError::Internal)?.unwrap_or_default();
    Ok(Json(DisplayPreferences {
        id: key.id,
        settings,
        remember_indexing: false,
        primary_image_height: 250,
        primary_image_width: 250,
        scroll_direction: "Horizontal",
        show_backdrop: true,
        remember_sorting: false,
        show_sidebar: false,
        client: key.client,
    }))
}

async fn save_display_preferences(
    State(jellyfin): State<Jellyfin>,
    key: DisplayKey,
    body: Result<Json<BTreeMap<String, serde_json::Value>>, axum::extract::rejection::JsonRejection>,
) -> JfResult<StatusCode> {
    // A malformed body must never be taken as an empty object (a reset).
    let stored = DisplaySettings::read(body.map_err(|_| INVALID_DISPLAY)?.0)?.into_storage()?;
    let accounts = &jellyfin.inner.accounts;
    match accounts.save_jellyfin_preferences(&key.token, &key.client, &key.id, stored.as_deref()).await {
        Ok(true) => Ok(StatusCode::NO_CONTENT),
        Ok(false) => Err(JfError::BadRequest("jellyfin.tooManyDisplayPreferences")),
        Err(AccountsError::NotFound) => Err(JfError::Unauthorized),
        Err(err) => Err(err.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_as_jellyfin_writes_them() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.0000000Z");
        assert_eq!(iso(1_795_000_000_123), "2026-11-18T11:06:40.1230000Z");
    }

    #[test]
    fn the_port_comes_from_the_host() {
        let direct = proxies::Client::default();
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "nas.local:2674".parse().unwrap());
        assert_eq!(request_port(&headers, &direct), 2674);
        headers.insert(header::HOST, "[::1]".parse().unwrap());
        assert_eq!(request_port(&headers, &direct), 80);
        headers.insert(header::HOST, "[::1]:2674".parse().unwrap());
        assert_eq!(request_port(&headers, &direct), 2674);
        // Only a named proxy says HTTPS, or the host asked for.
        headers.insert(header::HOST, "localhost".parse().unwrap());
        headers.insert("x-forwarded-proto", "https".parse().unwrap());
        assert_eq!(request_port(&headers, &direct), 80);
        let proxied = proxies::Client { https: true, ..proxies::Client::default() };
        assert_eq!(request_port(&headers, &proxied), 443);
        let host = proxies::Client { host: Some("media.example.org:8443".into()), ..proxied };
        assert_eq!(request_port(&headers, &host), 8443);
    }
}
