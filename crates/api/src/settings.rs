//! The server's settings, for administrators (web.md#administration): its
//! name, language, country and time zone (Settings → Server), and how it plays
//! (Settings → Playback). Each saves when it's sent; none needs a restart.

use accounts::{Accounts, AccountsError, SavedZone};
use axum::Json;
use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{Catalog, CatalogError};
use context::Zone;
use i18n::Text;
use playback::settings::{
    CONVERSIONS_BUDGET_AT_MOST_GB, CONVERSIONS_BUDGET_GB, LOW_DISK_AT_MOST_GB, LOW_DISK_AT_MOST_PERCENT, LOW_DISK_GB,
    LOW_DISK_PERCENT, STREAMS_AT_MOST, VIDEO_CONVERSIONS_AT_MOST,
};
use playback::{PictureSubtitles, SettingsError};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{admin, invalid, publish};

/// The server's name, language, country and time zone.
#[derive(Serialize, ToSchema)]
pub(crate) struct ServerSettings {
    /// Show a shared backdrop before sign-in. Off by default.
    sign_in_art: bool,
    /// What people see signing in; none until it's named.
    name: Option<String>,
    /// The BCP 47 language titles and summaries are fetched in, for
    /// libraries that follow the server's.
    language: String,
    /// The ISO 3166 country for age ratings and streaming services, for
    /// libraries that follow the server's.
    country: String,
    /// The IANA time zone the server runs in (`Europe/London`): the daily
    /// backup's time and birthdays' months are read in it. The host's
    /// until one is set.
    time_zone: String,
    /// Whether `time_zone` was set, rather than the host's followed.
    time_zone_set: bool,
    /// A time zone saved that this version's time zone database doesn't
    /// know (one a later release of it dropped): the host's is followed in
    /// its place, and `time_zone_set` is false. Left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    unknown_time_zone: Option<String>,
    /// The host's time zone: `TZ` (as Docker is given it), else the
    /// system's, else `UTC`.
    host_time_zone: String,
}

/// What changes; a field not sent stays.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ServerSettingsChange {
    /// Show a shared backdrop before sign-in. Off by default.
    sign_in_art: Option<bool>,
    /// 1 to 64 characters.
    name: Option<String>,
    /// A BCP 47 language tag: `en`, `fr`, `pt-BR`.
    language: Option<String>,
    /// Two capital letters: `US`, `GB`.
    country: Option<String>,
    /// An IANA time zone (`Europe/London`), or null to follow the host's.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    time_zone: Option<Option<String>>,
}

/// What's looked up again in the background after a change: each
/// library's works still waiting for a match, at once, in its new language
/// or country, and the works matched already, fetched again in it.
#[derive(Serialize, ToSchema)]
pub(crate) struct Refetch {
    /// `titles`: the language changed, which titles and summaries are in;
    /// `ratings`: the country changed, which age ratings and streaming
    /// services are for.
    what: &'static str,
    /// The libraries that followed the server's, and now fetch in the new
    /// one.
    libraries: Vec<Uuid>,
}

/// The settings as saved, and what that set going.
#[derive(Serialize, ToSchema)]
pub(crate) struct ServerSettingsSaved {
    settings: ServerSettings,
    refetch: Vec<Refetch>,
}

async fn read(state: &AppState) -> Result<ServerSettings, Box<Response>> {
    let name = state.accounts.server_name().await.map_err(|err| Box::new(accounts_failed(&err)))?;
    let defaults = state.catalog.defaults().await.map_err(|err| Box::new(catalog_failed(&err)))?;
    let saved = state.accounts.saved_time_zone().await.map_err(|err| Box::new(accounts_failed(&err)))?;
    let host = Zone::host();
    Ok(ServerSettings {
        sign_in_art: state.accounts.sign_in_art().await.map_err(|err| Box::new(accounts_failed(&err)))?,
        name,
        language: defaults.language,
        country: defaults.country,
        time_zone: saved.zone().name().to_owned(),
        time_zone_set: matches!(saved, SavedZone::Set(_)),
        unknown_time_zone: match saved {
            SavedZone::Unknown(name) => Some(name),
            SavedZone::Host | SavedZone::Set(_) => None,
        },
        host_time_zone: host.name().to_owned(),
    })
}

/// The server's name, language, country and time zone.
#[utoipa::path(
    get,
    path = "/server/settings",
    operation_id = "get_server_settings",
    tag = "server",
    responses(
        (status = 200, description = "The settings", body = ServerSettings),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_server(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    match read(&state).await {
        Ok(settings) => Json(settings).into_response(),
        Err(response) => *response,
    }
}

/// Changes the server's name, language, country or time zone, all of them
/// or none; a new time zone applies at once. A
/// library that follows the server's language or country takes the new
/// one, and what's in it is looked up again in it, in the background:
/// what's waiting for a match, and what's matched already. The answer
/// says which libraries.
#[utoipa::path(
    patch,
    path = "/server/settings",
    operation_id = "change_server_settings",
    tag = "server",
    request_body = ServerSettingsChange,
    responses(
        (status = 200, description = "Saved", body = ServerSettingsSaved),
        (status = 400, description = "The body isn't settings", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "A field can't be used; `details.fields` says which", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_server(
    State(state): State<AppState>,
    headers: HeaderMap,
    change: Result<Json<ServerSettingsChange>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Json(change)) = change else {
        return ApiError::new(ErrorCode::BadRequest, "settings.notSettings").into_response();
    };
    // Every field is checked before any is saved.
    let name = match change.name.as_deref().map(Accounts::check_server_name).transpose() {
        Ok(name) => name,
        Err(AccountsError::Invalid { .. }) => {
            return invalid("name", Text::new("auth.nameLength").with("most", accounts::NAME_AT_MOST));
        }
        Err(err) => return accounts_failed(&err),
    };
    for (field, wrong) in [
        ("language", change.language.as_deref().is_some_and(|l| !catalog::is_language(l))),
        ("country", change.country.as_deref().is_some_and(|c| !catalog::is_country(c))),
    ] {
        if wrong {
            let why = if field == "language" { "catalog.invalid.notALanguage" } else { "catalog.invalid.notACountry" };
            return invalid(field, why);
        }
    }
    let zone = match &change.time_zone {
        None => None,
        Some(None) => Some(None),
        Some(Some(name)) => match Zone::named(name) {
            Some(zone) => Some(Some(zone)),
            None => return invalid("time_zone", "settings.notATimeZone"),
        },
    };
    // The name and the language and country are saved together, or none
    // of them; what the language and country move is followed up at once,
    // below.
    let mut tx = match state.db.write().await {
        Ok(tx) => tx,
        Err(err) => return save_failed(&err),
    };
    // The country and zone as saved, read once no other change can be
    // saved, to tell whether they change: an unreadable one counts as
    // changed.
    let (old_language, old_country) = state.catalog.defaults().await.ok().map(|d| (d.language, d.country)).unzip();
    let old_zone = state.accounts.time_zone().await.ok();
    // Ratings given without a country read the server's, and birthdays'
    // limits its month: a change to either is told before it's saved, so
    // a play starting meanwhile reads its limits again.
    let country_changed = change.country.as_deref().is_some_and(|c| old_country.as_deref() != Some(c));
    let zone_changed = zone.as_ref().is_some_and(|z| {
        let new = z.clone().unwrap_or_else(Zone::host);
        old_zone.as_ref().is_none_or(|old| old.name() != new.name())
    });
    let changing = (country_changed || zone_changed)
        .then(|| crate::profile_limits::changing(&state, playback::LimitsChange::Everything));
    if let Some(enabled) = change.sign_in_art
        && let Err(err) = Accounts::set_sign_in_art_in(&mut tx, enabled).await
    {
        return accounts_failed(&err);
    }
    if let Some(name) = name
        && let Err(err) = Accounts::set_server_name_in(&mut tx, &name).await
    {
        return accounts_failed(&err);
    }
    if let Some(zone) = &zone
        && let Err(err) = Accounts::set_time_zone_in(&mut tx, zone.as_ref()).await
    {
        return accounts_failed(&err);
    }
    let changed = match Catalog::set_defaults_in(&mut tx, change.language.as_deref(), change.country.as_deref()).await {
        Ok(changed) => changed,
        Err(err) => return catalog_failed(&err),
    };
    if let Err(err) = tx.commit().await {
        return save_failed(&err);
    }
    if zone.is_some() {
        // What's saved now, not what this request sent: another change may
        // have been saved since. Read and applied one request at a time, so
        // the last applied is the newest saved.
        static APPLYING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _applying = APPLYING.lock().await;
        match state.accounts.time_zone().await {
            Ok(zone) => {
                tracing::info!(zone = zone.name(), "the server's time zone changed");
                state.context.set_zone(zone);
            }
            // Saved all the same: the next start applies it.
            Err(err) => {
                tracing::error!("the time zone just saved can't be read back, so it applies at the next start: {err}")
            }
        }
    }
    // The words people read follow the server's language too, and Live
    // TV's groups sorted A to Z its rules.
    crate::language::forget_server_language(&state);
    if change.language.as_deref().is_some_and(|l| old_language.as_deref() != Some(l)) {
        // Profiles whose own language is the server's are told, as when
        // their own changes, so their open clients are shown in it; and
        // remotes choose theirs again, as any may fall back to it.
        state.hub.server_language_changed();
        match state.accounts.following_server_language().await {
            Ok(profiles) => {
                for profile in profiles {
                    state.hub.publish(crate::Event::languages_changed(profile));
                }
            }
            Err(err) => tracing::warn!("the profiles following the server's language can't be told: {err}"),
        }
        if let Some(live) = state.live.get().cloned() {
            tokio::spawn(async move {
                if let Err(err) = live.rebuild().await {
                    tracing::warn!("Live TV's groups can't be sorted by the new language yet: {err}");
                }
            });
        }
    }
    // Who may see works, now playing too, may have changed.
    if let Some(changing) = changing {
        crate::profile_limits::end_what_isnt_seen(&state, changing).await;
    }
    let mut refetch = Vec::new();
    for (what, libraries) in [("titles", changed.language_followed), ("ratings", changed.country_followed)] {
        if !libraries.is_empty() {
            refetch.push(Refetch { what, libraries });
        }
    }
    let mut followed: Vec<Uuid> = refetch.iter().flat_map(|r| r.libraries.iter().copied()).collect();
    followed.sort_unstable();
    followed.dedup();
    for library in followed {
        publish(&state, library);
        // Not the request's failure: the schedule matches within minutes.
        if let Err(err) = metadata::queue(&state.jobs, library, jobs::Class::Upkeep).await {
            tracing::error!(%library, "matching in the new language can't be queued: {err}");
        }
        if let Err(err) = metadata::refresh::queue(&state.jobs, library).await {
            tracing::error!(%library, "refreshing in the new language can't be queued: {err}");
        }
    }
    match read(&state).await {
        Ok(settings) => Json(ServerSettingsSaved { settings, refetch }).into_response(),
        Err(response) => *response,
    }
}

/// The transcoder that's running.
#[derive(Serialize, ToSchema)]
pub(crate) struct TranscoderView {
    /// Its program's version.
    version: String,
    /// FFmpeg's version, as it reports it.
    ffmpeg: Option<String>,
    /// The hardware video encoders that passed its test, best first:
    /// FFmpeg's names (`h264_qsv`, `hevc_nvenc`).
    hardware: Vec<String>,
    /// This computer's cores, which the managed transcoder may use.
    cores: usize,
    /// Whether it draws picture subtitles into the video.
    burns_pictures: bool,
    /// Rockchip's video engines can't read which chip they're on (a
    /// container that hides the device tree), so they convert H.264 and
    /// none of HEVC, VP9 or AV1: HEVC failed the transcoder's test on
    /// them.
    rockchip_chip_unknown: bool,
    /// Where `rockchip_chip_unknown`, what hides the device tree, each with
    /// its own fix: `masked` (Docker hides it), `apparmor` or `selinux`
    /// (that security module refuses reading it). None where the
    /// transcoder doesn't say.
    #[serde(skip_serializing_if = "Option::is_none")]
    rockchip_chip_hidden: Option<ChipHiddenView>,
}

/// What hides the device tree from Rockchip's video engines.
#[derive(Serialize, ToSchema, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum ChipHiddenView {
    /// Docker hides it (no `systempaths=unconfined`).
    Masked,
    /// AppArmor refuses reading it.
    Apparmor,
    /// SELinux refuses reading it.
    Selinux,
}

impl From<transcoder_api::ChipHidden> for ChipHiddenView {
    fn from(cause: transcoder_api::ChipHidden) -> Self {
        match cause {
            transcoder_api::ChipHidden::Masked => Self::Masked,
            transcoder_api::ChipHidden::Apparmor => Self::Apparmor,
            transcoder_api::ChipHidden::Selinux => Self::Selinux,
        }
    }
}

/// A limit: what's in force, what an administrator set, and the default.
#[derive(Serialize, ToSchema)]
pub(crate) struct LimitView {
    /// In force now; none without a transcoder.
    value: Option<u32>,
    /// What an administrator set; none follows the default.
    set: Option<u32>,
    /// What the hardware gives; none without a transcoder.
    default: Option<u32>,
    /// The most it can be set to.
    at_most: u32,
}

/// How the server plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlaybackSettingsView {
    /// The transcoder; none while it isn't running.
    transcoder: Option<TranscoderView>,
    /// Video conversions at once.
    video_conversions: LimitView,
    /// Streams through the transcoder at once, video conversions included.
    streams: LimitView,
    /// Whether video is converted for devices that can't play it. Off,
    /// they play only copies whose video they play as it is; audio is
    /// still converted.
    convert_video: bool,
    /// Picture subtitles a player can't draw: `burn` into the picture, or
    /// leave them `off` on that player.
    picture_subtitles: &'static str,
    /// What converted downloads' files may take on the server, in GB
    /// (1,000,000,000 bytes): past it, the oldest no device is collecting
    /// goes first. 50 unless set.
    conversions_budget_gb: u32,
    /// The most it can be set to, in GB.
    conversions_budget_at_most_gb: u32,
    /// What converted downloads' files take there now, in bytes; null
    /// where it can't be read (downloads not started yet).
    conversions_in_use_bytes: Option<u64>,
    /// A disk is low with less than this free, in GB, or than
    /// `low_disk_percent` of it where that's less: administrators are
    /// warned, and new downloads wait. 5 unless set. Never less than where
    /// downloads under way stop (1 GB, or 5 % of the disk where that's
    /// less), however little is set.
    low_disk_gb: u32,
    /// The most it can be set to, in GB.
    low_disk_at_most_gb: u32,
    /// The share of the disk, in percent. 5 unless set.
    low_disk_percent: u32,
    /// The most it can be set to, in percent.
    low_disk_at_most_percent: u32,
}

/// What changes; a field not sent stays. A limit sent as null follows its
/// default again.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaybackSettingsChange {
    /// 1 to 32, or null for the default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<u32>)]
    video_conversions: Option<Option<u32>>,
    /// 1 to 64, or null for the default.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<u32>)]
    streams: Option<Option<u32>>,
    convert_video: Option<bool>,
    /// `burn` or `off`.
    picture_subtitles: Option<String>,
    /// 1 to 100000, or null for the default (50).
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<u32>)]
    conversions_budget_gb: Option<Option<u32>>,
    /// 1 to 1000, or null for the default (5).
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<u32>)]
    low_disk_gb: Option<Option<u32>>,
    /// 1 to 50, or null for the default (5).
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<u32>)]
    low_disk_percent: Option<Option<u32>>,
}

/// A field that may be sent as null: `Some(None)` then, and `None` when
/// it isn't sent (with `#[serde(default)]`).
pub(crate) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

fn playback_view(
    playback: &playback::Playback,
    settings: playback::Settings,
    in_use: Option<u64>,
) -> PlaybackSettingsView {
    let transcoder = playback.transcoder().map(|t| {
        let info = t.info();
        TranscoderView {
            version: info.version.clone(),
            ffmpeg: info.capabilities.ffmpeg_version.clone(),
            hardware: info.capabilities.encoders.iter().filter(|e| e.hardware).map(|e| e.name.clone()).collect(),
            cores: std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
            burns_pictures: info.capabilities.subtitle_burn_image,
            rockchip_chip_unknown: info.capabilities.rockchip_chip_unknown,
            rockchip_chip_hidden: info.capabilities.rockchip_chip_hidden.map(ChipHiddenView::from),
        }
    });
    let count = |n: usize| u32::try_from(n).ok();
    let (value, default) = (playback.conversion_limits_with(settings), playback.default_limits());
    PlaybackSettingsView {
        transcoder,
        video_conversions: LimitView {
            value: value.and_then(|(_, v)| count(v)),
            set: settings.video_conversions,
            default: default.and_then(|(_, v)| count(v)),
            at_most: VIDEO_CONVERSIONS_AT_MOST,
        },
        streams: LimitView {
            value: value.and_then(|(s, _)| count(s)),
            set: settings.streams,
            default: default.and_then(|(s, _)| count(s)),
            at_most: STREAMS_AT_MOST,
        },
        convert_video: settings.convert_video,
        picture_subtitles: settings.picture_subtitles.as_str(),
        conversions_budget_gb: settings.conversions_budget_gb,
        conversions_budget_at_most_gb: CONVERSIONS_BUDGET_AT_MOST_GB,
        conversions_in_use_bytes: in_use,
        low_disk_gb: settings.low_disk_gb,
        low_disk_at_most_gb: LOW_DISK_AT_MOST_GB,
        low_disk_percent: settings.low_disk_percent,
        low_disk_at_most_percent: LOW_DISK_AT_MOST_PERCENT,
    }
}

/// What converted downloads' files take now, where it can be read.
pub(crate) async fn in_use(state: &AppState) -> Option<u64> {
    let downloads = state.downloads.get()?;
    match downloads.held_bytes().await {
        Ok(bytes) => Some(bytes),
        Err(err) => {
            tracing::warn!("the space converted downloads take can't be read: {err}");
            None
        }
    }
}

fn no_playback() -> Response {
    ApiError::new(ErrorCode::Unavailable, "settings.noPlayback").into_response()
}

/// How the server plays: its transcoder, limits, video conversion,
/// picture subtitles, the space for converted downloads and when a disk is
/// low.
#[utoipa::path(
    get,
    path = "/playback/settings",
    operation_id = "get_playback_settings",
    tag = "playback",
    responses(
        (status = 200, description = "The settings", body = PlaybackSettingsView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 503, description = "The server has no playback", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_playback(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    match state.playback.get() {
        Some(playback) => Json(playback_view(playback, playback.settings(), in_use(&state).await)).into_response(),
        None => no_playback(),
    }
}

/// Changes how the server plays. Plays from now on follow it; streams
/// already playing go on as they are.
#[utoipa::path(
    patch,
    path = "/playback/settings",
    operation_id = "change_playback_settings",
    tag = "playback",
    request_body = PlaybackSettingsChange,
    responses(
        (status = 200, description = "Saved", body = PlaybackSettingsView),
        (status = 400, description = "The body isn't settings", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "A field can't be used; `details.fields` says which", body = ApiError),
        (status = 503, description = "The server has no playback", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change_playback(
    State(state): State<AppState>,
    headers: HeaderMap,
    change: Result<Json<PlaybackSettingsChange>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Json(change)) = change else {
        return ApiError::new(ErrorCode::BadRequest, "settings.notPlaybackSettings").into_response();
    };
    let Some(playback) = state.playback.get() else {
        return no_playback();
    };
    let pictures = match change.picture_subtitles.as_deref().map(PictureSubtitles::parse) {
        None => None,
        Some(Some(pictures)) => Some(pictures),
        Some(None) => return invalid("picture_subtitles", "settings.pictureSubtitles"),
    };
    let saved = playback
        .change_settings(|settings| {
            if let Some(n) = change.video_conversions {
                settings.video_conversions = n;
            }
            if let Some(n) = change.streams {
                settings.streams = n;
            }
            if let Some(on) = change.convert_video {
                settings.convert_video = on;
            }
            if let Some(pictures) = pictures {
                settings.picture_subtitles = pictures;
            }
            if let Some(gb) = change.conversions_budget_gb {
                settings.conversions_budget_gb = gb.unwrap_or(CONVERSIONS_BUDGET_GB);
            }
            if let Some(gb) = change.low_disk_gb {
                settings.low_disk_gb = gb.unwrap_or(LOW_DISK_GB);
            }
            if let Some(percent) = change.low_disk_percent {
                settings.low_disk_percent = percent.unwrap_or(LOW_DISK_PERCENT);
            }
        })
        .await;
    match saved {
        Ok(saved) => Json(playback_view(playback, saved, in_use(&state).await)).into_response(),
        Err(SettingsError::Invalid { field, why, most }) => invalid(field, Text::new(why).with("most", most)),
        Err(err) => {
            tracing::error!("the playback settings can't be saved: {err}");
            ApiError::new(ErrorCode::Internal, "settings.playbackNotSaved").into_response()
        }
    }
}

fn accounts_failed(err: &AccountsError) -> Response {
    tracing::error!("the server's name or time zone can't be read or written: {err}");
    ApiError::new(ErrorCode::Internal, "settings.unreadable").into_response()
}

fn save_failed(err: &dyn std::fmt::Display) -> Response {
    tracing::error!("the server's settings can't be saved: {err}");
    ApiError::new(ErrorCode::Internal, "settings.unreadable").into_response()
}

fn catalog_failed(err: &CatalogError) -> Response {
    if let Some(refused) = ApiError::from_catalog(err) {
        return refused.into_response();
    }
    tracing::error!("the server's language and country can't be read or written: {err}");
    ApiError::new(ErrorCode::Internal, "settings.unreadable").into_response()
}
