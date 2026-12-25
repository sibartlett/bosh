//! Activity's History, for administrators ([web.md](../../../specs/web.md#activity)):
//! plays across the server, newest first, filtered by profile, library and
//! device; and how long they're kept, Settings → Server → History
//! ([ops.md](../../../specs/ops.md#history-and-the-dashboards-numbers)).
//!
//! Who sees whose plays is playback's query's: the owner sees everyone's,
//! another administrator members' accounts' and their own account's
//! ([accounts.md](../../../specs/accounts.md#sessions)). A filter naming a
//! profile they don't see answers as an unknown one does: with nothing.

use std::collections::HashMap;

use axum::Json;
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::{Access, EpisodePlace};
use context::time::rfc3339;
use playback::{HistoryFilter, Keep, Play};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::artwork::PictureInfo;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::admin;
use crate::paging;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct HistoryQuery {
    /// Only this profile's plays.
    profile: Option<Uuid>,
    /// Only plays of copies in this library.
    library: Option<Uuid>,
    /// Only plays on a device of this name, as `choices.devices` lists it.
    device: Option<String>,
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// The page after this one: an earlier answer's `next`.
    after: Option<String>,
}

/// Something, as History names it.
#[derive(Serialize, ToSchema)]
pub(crate) struct NamedRef {
    id: Uuid,
    name: String,
}

/// Who played.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlayProfile {
    id: Uuid,
    name: String,
    /// Its picture's address; none without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    picture: Option<String>,
}

/// What was played.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlayedWork {
    id: Uuid,
    /// `movie`, `episode`…
    kind: String,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    year: Option<i64>,
    /// An episode's show, its season and number.
    #[serde(skip_serializing_if = "Option::is_none")]
    show: Option<NamedRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    season: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    episode: Option<f64>,
    /// Where an episode is on its show's page.
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<PlayedPlace>,
    /// A still or backdrop, once fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    picture: Option<PictureInfo>,
}

/// An episode's season and number in its show's own order, which its show's
/// page goes by: not always those it aired as.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlayedPlace {
    #[serde(skip_serializing_if = "Option::is_none")]
    season: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<i64>,
    /// The last episode its file holds, for two episodes in one file
    /// ("S1 E1–2").
    #[serde(skip_serializing_if = "Option::is_none")]
    last_number: Option<i64>,
}

/// The device it played on, as its app named it then.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlayDevice {
    name: String,
    /// `browser`, `jellyfin`, `cast` or `airplay`; `plex` for a play
    /// brought from Plex.
    kind: String,
    /// "Bosh", "Swiftfin", "Google Cast"; empty where none was said.
    app: String,
    version: String,
}

/// A play.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlayView {
    id: Uuid,
    profile: PlayProfile,
    work: PlayedWork,
    /// The library its copy was in.
    #[serde(skip_serializing_if = "Option::is_none")]
    library: Option<NamedRef>,
    device: PlayDevice,
    /// How it played, last: `direct` (as it is), `remux` (streamed),
    /// `audio` (streamed, audio converted) or `transcode` (video
    /// converted).
    method: String,
    started: String,
    /// None while it plays.
    #[serde(skip_serializing_if = "Option::is_none")]
    ended: Option<String>,
    /// How long it played.
    played_ms: i64,
    /// Where it stopped, and how long the copy is.
    #[serde(skip_serializing_if = "Option::is_none")]
    position_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// Played past where it counts as watched.
    finished: bool,
}

/// What History's filters offer: what's in the history the caller sees.
#[derive(Serialize, ToSchema)]
pub(crate) struct HistoryChoicesView {
    profiles: Vec<NamedRef>,
    libraries: Vec<NamedRef>,
    devices: Vec<String>,
}

/// A page of History.
#[derive(Serialize, ToSchema)]
pub(crate) struct HistoryView {
    /// Newest first.
    items: Vec<PlayView>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    choices: HistoryChoicesView,
    /// How long plays are kept: `3m`, `1y`, `2y` or `forever`.
    kept: &'static str,
}

/// Plays across the server the caller may see, newest first, a page at a time,
/// filtered by profile, library and device, with the filters' choices. The
/// owner sees everyone's; another administrator sees members' accounts'
/// and their own account's.
#[utoipa::path(
    get,
    path = "/activity/history",
    operation_id = "get_activity_history",
    tag = "activity",
    params(HistoryQuery),
    responses(
        (status = 200, description = "A page of plays", body = HistoryView),
        (status = 400, description = "`limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "A filter can't be read", body = ApiError),
        (status = 503, description = "The server has no playback", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::Invalid, "activity.notAFilter").into_response();
    };
    let limit = take!(paging::limit(query.limit));
    // Where the page before ended: its last play's start, and its id.
    let before = match paging::after::<i64>(query.after.as_deref()) {
        Ok(after) => after.map(|(id, at)| (at, id)),
        Err(response) => return *response,
    };
    let Some(playback) = state.playback.get() else { return unavailable() };
    let device = query.device.filter(|d| !d.is_empty());
    let filter = HistoryFilter { profile: query.profile, library: query.library, device, before, limit: Some(limit) };
    let read = async {
        let page = playback.history(viewer.profile, &filter).await?;
        let choices = playback.history_choices(viewer.profile).await?;
        let kept = playback.history_kept().await?;
        Ok::<_, db::DbError>((page, choices, kept))
    };
    let (page, choices, kept) = match read.await {
        Ok(read) => read,
        Err(err) => return unreadable(&err),
    };
    let (pictures, places) = tokio::join!(pictures(&state, &page.plays), places(&state, &page.plays));
    Json(HistoryView {
        items: page.plays.into_iter().map(|play| play_view(play, &pictures, &places)).collect(),
        next: page.next.map(|(at, id)| paging::write_keys(id, &at)),
        choices: HistoryChoicesView {
            profiles: choices.profiles.into_iter().map(|(id, name)| NamedRef { id, name }).collect(),
            libraries: choices.libraries.into_iter().map(|(id, name)| NamedRef { id, name }).collect(),
            devices: choices.devices,
        },
        kept: keep_code(kept),
    })
    .into_response()
}

/// Each play's picture: an episode's still, else the work's backdrop, else
/// its show's.
async fn pictures(state: &AppState, plays: &[Play]) -> HashMap<Uuid, PictureInfo> {
    let works: Vec<Uuid> = plays.iter().map(|p| p.work).collect();
    let shows: Vec<Uuid> = plays.iter().filter_map(|p| p.show.as_ref().map(|s| s.0)).collect();
    let catalog = &state.catalog;
    let (thumbs, backdrops, show_backdrops) = tokio::join!(
        catalog.chosen_pictures(&works, "thumb"),
        catalog.chosen_pictures(&works, "backdrop"),
        catalog.chosen_pictures(&shows, "backdrop"),
    );
    let (mut thumbs, mut backdrops, show_backdrops) =
        (thumbs.unwrap_or_default(), backdrops.unwrap_or_default(), show_backdrops.unwrap_or_default());
    let mut found = HashMap::new();
    for play in plays {
        if found.contains_key(&play.work) {
            continue;
        }
        let picture = thumbs
            .remove(&play.work)
            .map(|p| PictureInfo::new(play.work, p))
            .or_else(|| backdrops.remove(&play.work).map(|p| PictureInfo::new(play.work, p)))
            .or_else(|| {
                let show = play.show.as_ref()?.0;
                show_backdrops.get(&show).cloned().map(|p| PictureInfo::new(show, p))
            });
        if let Some(picture) = picture {
            found.insert(play.work, picture);
        }
    }
    found
}

/// Where each episode played is on its show's page; those not read are
/// left out, and open the show.
async fn places(state: &AppState, plays: &[Play]) -> HashMap<Uuid, EpisodePlace> {
    let episodes: Vec<Uuid> = plays.iter().filter(|p| p.show.is_some()).map(|p| p.work).collect();
    if episodes.is_empty() {
        return HashMap::new();
    }
    // The caller sees the play and its show's name already.
    state.catalog.episode_places(&Access::everything(), &episodes).await.unwrap_or_default()
}

fn play_view(play: Play, pictures: &HashMap<Uuid, PictureInfo>, places: &HashMap<Uuid, EpisodePlace>) -> PlayView {
    PlayView {
        id: play.id,
        profile: PlayProfile {
            id: play.profile,
            name: play.profile_name,
            picture: crate::household::picture_address(play.profile, play.profile_picture),
        },
        work: PlayedWork {
            id: play.work,
            kind: play.kind,
            title: play.title,
            year: play.year,
            show: play.show.map(|(id, name)| NamedRef { id, name }),
            season: play.season,
            episode: play.episode,
            place: places.get(&play.work).map(|p| PlayedPlace {
                season: p.season,
                number: p.number,
                last_number: p.last_number,
            }),
            picture: pictures.get(&play.work).cloned(),
        },
        library: play.library.map(|(id, name)| NamedRef { id, name }),
        device: PlayDevice { name: play.device_name, kind: play.device_kind, app: play.app, version: play.app_version },
        method: play.method,
        started: rfc3339(play.started),
        ended: play.ended.map(rfc3339),
        played_ms: play.played_ms,
        position_ms: play.position_ms,
        duration_ms: play.duration_ms,
        finished: play.finished,
    }
}

/// How long plays are kept.
#[derive(Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct HistoryKept {
    /// `3m`, `1y` (the default), `2y` or `forever`.
    keep: String,
}

/// How long History's plays are kept (Settings → Server → History).
#[utoipa::path(
    get,
    path = "/server/history",
    operation_id = "get_history_kept",
    tag = "activity",
    responses(
        (status = 200, description = "How long", body = HistoryKept),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server has no playback", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn get_kept(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Some(playback) = state.playback.get() else { return unavailable() };
    match playback.history_kept().await {
        Ok(keep) => Json(HistoryKept { keep: keep_code(keep).to_owned() }).into_response(),
        Err(err) => unreadable(&err),
    }
}

/// Sets how long History's plays are kept. Shortening it removes the plays
/// older than that within the hour (ask how many first:
/// `/server/history/kept-out`); lengthening it brings back nothing
/// already removed.
#[utoipa::path(
    put,
    path = "/server/history",
    operation_id = "set_history_kept",
    tag = "activity",
    request_body = HistoryKept,
    responses(
        (status = 200, description = "Saved", body = HistoryKept),
        (status = 400, description = "The body isn't how long", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "`keep` isn't one of them", body = ApiError),
        (status = 503, description = "The server has no playback", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn set_kept(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<HistoryKept>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Json(body)) = body else {
        return ApiError::new(ErrorCode::BadRequest, "activity.notAKeep").into_response();
    };
    let Some(keep) = keep_of(&body.keep) else {
        return ApiError::invalid("keep", "activity.notAKeep").into_response();
    };
    let Some(playback) = state.playback.get() else { return unavailable() };
    match playback.set_history_kept(keep, Some(&state.jobs)).await {
        Ok(()) => Json(HistoryKept { keep: keep_code(keep).to_owned() }).into_response(),
        Err(err) => unreadable(&err),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct KeptOutQuery {
    /// `3m`, `1y`, `2y` or `forever`.
    keep: String,
}

/// What keeping plays for a time would remove now.
#[derive(Serialize, ToSchema)]
pub(crate) struct KeptOut {
    /// How many plays, for the owner. Another administrator isn't told:
    /// History doesn't show them every account's plays, and they all go.
    #[serde(skip_serializing_if = "Option::is_none")]
    plays: Option<u64>,
    /// Whether any plays go; always, for another administrator, who isn't
    /// told.
    any: bool,
    /// Those that ended before this; none for `forever`.
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<String>,
}

/// How many plays keeping them for `keep` would remove now, and from
/// before when: for the question before shortening it ("Remove 4,212
/// plays from before 26 November 2025?").
#[utoipa::path(
    get,
    path = "/server/history/kept-out",
    operation_id = "get_history_kept_out",
    tag = "activity",
    params(KeptOutQuery),
    responses(
        (status = 200, description = "What would go", body = KeptOut),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "`keep` isn't one of them", body = ApiError),
        (status = 503, description = "The server has no playback", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn kept_out(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<KeptOutQuery>, QueryRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let Some(keep) = query.ok().and_then(|Query(q)| keep_of(&q.keep)) else {
        return ApiError::invalid("keep", "activity.notAKeep").into_response();
    };
    let Some(playback) = state.playback.get() else { return unavailable() };
    match playback.plays_kept_out(viewer.profile, keep).await {
        Ok(out) => Json(KeptOut { plays: out.plays, any: out.any, before: out.before.map(rfc3339) }).into_response(),
        Err(err) => unreadable(&err),
    }
}

/// Says what the browser `headers` come from is, as History names it:
/// `named`, the name the person gave it, else its browser and system
/// ("Firefox on Windows", in the server's language), for `who`'s plays. A
/// failure only leaves the play's device unnamed.
pub(crate) async fn describe_browser(state: &AppState, headers: &HeaderMap, who: playback::Who, named: Option<String>) {
    let Some(playback) = state.playback.get() else { return };
    let name = named_or_worded(state, headers, named).await;
    let about =
        playback::DeviceAbout { kind: playback::DeviceKind::Browser, name, app: "Bosh".into(), version: String::new() };
    if let Err(err) = playback.describe_device(who, &about).await {
        tracing::warn!("a browser playing can't be named for History: {err}");
    }
}

/// The name the person gave the account's browser `device`, if they gave one
/// (playback.md#an-accounts-devices): what Activity, History and the
/// queue call it. One that can't be read now is none.
pub(crate) async fn chosen_name(state: &AppState, account: Uuid, device: Uuid) -> Option<String> {
    state
        .downloads
        .get()?
        .naming(account, device, false)
        .await
        .inspect_err(|err| tracing::warn!("a device's name can't be read: {err}"))
        .ok()?
        .chosen
}

/// The name of the device a queue's entry is added from: the one the
/// person gave the browser that asks (`X-Bosh-Device`), else its browser
/// and system as History names them.
pub(crate) async fn asking_device_name(state: &AppState, headers: &HeaderMap, account: Uuid) -> String {
    let device = headers.get(DEVICE_HEADER).and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<Uuid>().ok());
    let named = match device {
        Some(device) => chosen_name(state, account, device).await,
        None => None,
    };
    named_or_worded(state, headers, named).await
}

/// `named`, else the browser `headers` come from as History names it.
async fn named_or_worded(state: &AppState, headers: &HeaderMap, named: Option<String>) -> String {
    match named {
        Some(name) => name,
        None => browser_name(state, headers).await,
    }
}

/// The header the web client names its browser's own id with, the device
/// id it plays with.
pub(crate) const DEVICE_HEADER: &str = "x-bosh-device";

/// What the browser `headers` come from is, as History names it ("Firefox
/// on Windows", in the server's language).
pub(crate) async fn browser_name(state: &AppState, headers: &HeaderMap) -> String {
    let agent = headers.get(axum::http::header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let (browser, system) = browser_and_system(agent);
    worded_browser(state, browser, system).await
}

/// A browser and system as the server words them ("Firefox on Windows",
/// in the server's language).
pub(crate) async fn worded_browser(
    state: &AppState,
    browser: Option<targets::Browser>,
    system: Option<targets::System>,
) -> String {
    browser_words(browser, system, crate::language::server_language(state).await)
}

pub(crate) fn browser_words(
    browser: Option<targets::Browser>,
    system: Option<targets::System>,
    language: &'static str,
) -> String {
    let described = targets::Description {
        name: String::new(),
        kind: targets::TargetKind::Player,
        can: Vec::new(),
        profile: None,
        device: None,
        browser,
        system,
        app: None,
        on_tv: false,
    };
    described.worded(language)
}

/// The browser and system a `User-Agent` names, where they're ones the
/// server words.
pub(crate) fn browser_and_system(agent: &str) -> (Option<targets::Browser>, Option<targets::System>) {
    use targets::{Browser, System};
    let has = |part: &str| agent.contains(part);
    let browser = if has("Edg/") {
        Some(Browser::Edge)
    } else if has("OPR/") {
        Some(Browser::Opera)
    } else if has("Firefox/") || has("FxiOS/") {
        Some(Browser::Firefox)
    } else if has("Chrome/") || has("CriOS/") {
        Some(Browser::Chrome)
    } else if has("Safari/") {
        Some(Browser::Safari)
    } else {
        None
    };
    let system = if has("iPhone") {
        Some(System::Iphone)
    } else if has("iPad") {
        Some(System::Ipad)
    } else if has("Android") {
        Some(System::Android)
    } else if has("CrOS") {
        Some(System::Chromeos)
    } else if has("Macintosh") || has("Mac OS X") {
        Some(System::Mac)
    } else if has("Windows") {
        Some(System::Windows)
    } else if has("Linux") {
        Some(System::Linux)
    } else {
        None
    };
    (browser, system)
}

fn keep_code(keep: Keep) -> &'static str {
    match keep {
        Keep::ThreeMonths => "3m",
        Keep::OneYear => "1y",
        Keep::TwoYears => "2y",
        Keep::Forever => "forever",
    }
}

fn keep_of(code: &str) -> Option<Keep> {
    Some(match code {
        "3m" => Keep::ThreeMonths,
        "1y" => Keep::OneYear,
        "2y" => Keep::TwoYears,
        "forever" => Keep::Forever,
        _ => return None,
    })
}

fn unavailable() -> Response {
    ApiError::new(ErrorCode::Unavailable, "settings.noPlayback").into_response()
}

fn unreadable(err: &db::DbError) -> Response {
    internal_error!("activity.unreadable", "History can't be read or written: {err}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_and_its_system_are_read_from_its_user_agent() {
        use targets::{Browser, System};
        let firefox = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
        assert_eq!(browser_and_system(firefox), (Some(Browser::Firefox), Some(System::Windows)));
        let edge =
            "Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36 Edg/140.0";
        assert_eq!(browser_and_system(edge).0, Some(Browser::Edge));
        let safari = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
        assert_eq!(browser_and_system(safari), (Some(Browser::Safari), Some(System::Iphone)));
        let chrome = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";
        assert_eq!(browser_and_system(chrome), (Some(Browser::Chrome), Some(System::Mac)));
        assert_eq!(browser_and_system(""), (None, None));
    }

    #[test]
    fn keeps_read_back_as_written() {
        for keep in [Keep::ThreeMonths, Keep::OneYear, Keep::TwoYears, Keep::Forever] {
            assert_eq!(keep_of(keep_code(keep)), Some(keep));
        }
        assert_eq!(keep_of("6m"), None);
    }
}
