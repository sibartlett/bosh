//! Administrators' Activity (web.md#activity): the play sessions now, each
//! with who, the device, what, where it is and how it plays; stopping one
//! with a message; the queue of converted downloads; and the events that
//! keep the page live.
//!
//! **Whose activity**: the owner sees everyone's sessions; another
//! administrator, members' accounts' and their own account's, never the
//! owner's or other administrators' accounts', which answer as not there
//! (accounts.md#sessions). It's decided as each answer and event is made,
//! from the roles as they are then ([`accounts::Accounts::activity_profiles`]).

use std::collections::{HashMap, HashSet};

use accounts::household::Profile;
use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::ActivityWork;
use context::time::rfc3339;
use live::tuning::{Delivery, LiveSession};
use places::network::counts_home;
use playback::{ClientKind, Live, LiveChange, PlayState, StopNote};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::artwork::{PictureInfo, work_address};
use crate::auth::{error, session};
use crate::downloads::{DownloadSize, DownloadState, unreadable};
use crate::error::{ApiError, ErrorCode};
use crate::events::{Audience, Event, EventType, Hub};
use crate::household::picture_address;
use crate::places::{PlaceView, place_of_ip};
use crate::play::{OutputAnswer, PlayMethod, QualityName};

/// The play sessions the caller may see, newest first, with their totals.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivitySessions {
    items: Vec<ActivitySession>,
    totals: ActivityTotals,
}

/// The totals over the sessions listed: nothing of those left out.
#[derive(Serialize, ToSchema, Default, Debug, PartialEq, Eq)]
pub(crate) struct ActivityTotals {
    /// Sessions, paused ones among them.
    playing: u32,
    paused: u32,
    /// What they send now, in kbps, and of it what goes away from home.
    kbps: u64,
    away_kbps: u64,
    /// Sessions through the transcoder, and of them those converting video.
    transcoder: u32,
    converting_video: u32,
}

/// A play session, as Activity's card shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivitySession {
    id: Uuid,
    profile: ActivityProfile,
    device: ActivityDevice,
    work: ActivityWorkView,
    /// Where it is now, in milliseconds.
    position_ms: i64,
    duration_ms: Option<i64>,
    state: ActivityState,
    /// When it started (RFC 3339).
    started: String,
    /// Whether it plays from the home network; null when not known.
    home: Option<bool>,
    /// The address it plays from, where known.
    address: Option<String>,
    /// Where that address is (ops.md#places-for-addresses).
    place: Option<PlaceView>,
    method: PlayMethod,
    /// Why it plays this way, as `/play`'s decision's keys.
    reasons: Vec<String>,
    /// What the stream sends, of a copy of several parts in the one
    /// playing; null for `direct`.
    output: Option<OutputAnswer>,
    quality: ActivityQuality,
    copy: ActivityCopy,
    /// What it sends now, in kbps (its stream's bitrate while it plays, 0
    /// paused); null when not known.
    kbps: Option<u32>,
    /// A Live TV session's channel (`work.kind` is `live`, its title the
    /// program on now or the channel's name); null for a play session.
    #[serde(skip_serializing_if = "Option::is_none")]
    channel: Option<ActivityChannel>,
}

/// The channel a live session watches.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityChannel {
    id: Uuid,
    name: String,
    number: Option<String>,
    /// The program on now; null without a guide.
    program: Option<String>,
    /// Watched in the small player.
    small: bool,
    /// How far behind live it plays, in milliseconds.
    behind_ms: u64,
}

/// A profile, as Activity names it.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct ActivityProfile {
    id: Uuid,
    name: String,
    /// Its picture's address; null for none.
    picture: Option<String>,
}

/// What a session plays on.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityDevice {
    kind: DeviceKind,
    /// The name the person gave a browser, or a Jellyfin app's device of the
    /// caller's own account, as it is now, else as the app or cast device
    /// says it; null for a browser not named, named from `user_agent`.
    name: Option<String>,
    /// A Jellyfin app's name and version ("Swiftfin 1.3").
    app: Option<String>,
    /// A browser's user agent.
    user_agent: Option<String>,
    /// For a cast, who cast it.
    cast_by: Option<ActivityProfile>,
}

#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeviceKind {
    Browser,
    Jellyfin,
    Cast,
    Airplay,
}

#[derive(Serialize, ToSchema, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ActivityState {
    Playing,
    Paused,
    Buffering,
}

/// What plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityWorkView {
    id: Uuid,
    /// `movie`, `episode`, `video`, …
    kind: String,
    title: String,
    year: Option<i64>,
    /// An episode's show, season and number.
    show: Option<String>,
    season: Option<i64>,
    episode: Option<i64>,
    /// The last episode its file holds, for two episodes in one file.
    last_episode: Option<i64>,
    /// The library it's in.
    library: Option<String>,
    /// Its picture's address, a backdrop or still (the show's for an
    /// episode without its own); null for none.
    picture: Option<String>,
}

/// The quality chosen, and what plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityQuality {
    chosen: QualityName,
    playing: QualityName,
}

/// The copy it plays.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityCopy {
    id: Uuid,
    /// Its file as it is, where it was read; of several parts, the one
    /// playing.
    source: Option<SourceView>,
}

/// A copy's file as it is.
#[derive(Serialize, ToSchema)]
pub(crate) struct SourceView {
    container: Option<String>,
    kbps: Option<u32>,
    video: Option<SourceVideoView>,
    audio: Option<SourceAudioView>,
}

impl From<&playback::live::Source> for SourceView {
    fn from(source: &playback::live::Source) -> Self {
        Self {
            container: source.container.clone(),
            kbps: source.kbps,
            video: source.video.as_ref().map(|v| SourceVideoView {
                codec: v.codec.clone(),
                width: v.width,
                height: v.height,
                dynamic_range: v.dynamic_range.to_owned(),
                dv_profile: v.dv_profile,
            }),
            audio: source.audio.as_ref().map(|a| SourceAudioView {
                codec: a.codec.clone(),
                channels: a.channels,
                language: a.language.clone(),
            }),
        }
    }
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SourceVideoView {
    codec: String,
    width: Option<i64>,
    height: Option<i64>,
    /// `sdr`, `hdr10`, `hdr10plus`, `hlg` or `dolby_vision`.
    dynamic_range: String,
    dv_profile: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct SourceAudioView {
    codec: String,
    channels: Option<i64>,
    language: Option<String>,
}

/// The play sessions the caller may see in Activity, newest first, with
/// their totals: the owner sees everyone's; another administrator,
/// members' accounts' and their own account's.
#[utoipa::path(
    get,
    path = "/activity/sessions",
    operation_id = "list_activity_sessions",
    tag = "activity",
    responses(
        (status = 200, description = "The sessions", body = ActivitySessions),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn sessions(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let profiles = match state.accounts.activity_profiles(&viewer).await {
        Ok(profiles) => by_id(profiles),
        Err(err) => return error(err),
    };
    let live: Vec<Live> = match state.playback.get() {
        Some(playback) => playback.live().into_iter().filter(|s| profiles.contains_key(&s.profile)).collect(),
        None => Vec::new(),
    };
    let ids: Vec<Uuid> = live.iter().map(|s| s.work).collect();
    let works = match state.catalog.activity_works(&ids).await {
        Ok(works) => works,
        Err(err) => {
            tracing::error!("Activity can't read what plays: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
        }
    };
    let pictures = pictures(&state, &works).await;
    let home = crate::places::home(&state);
    let mut totals = totals(&live, &home);
    // Live TV's sessions among them (web.md#activity).
    let watching: Vec<LiveSession> = match state.tuning.get() {
        Some(tuning) => tuning.activity().await.into_iter().filter(|s| profiles.contains_key(&s.profile)).collect(),
        None => Vec::new(),
    };
    add_live_totals(&mut totals, &watching, &home);
    let whose = live.iter().map(|s| s.profile).chain(watching.iter().map(|s| s.profile));
    let accounts = whose.filter_map(|id| account_of(&profiles, id)).collect();
    let names = Names::read(&state, viewer.account, accounts).await;
    let mut items: Vec<(i64, ActivitySession)> = live
        .into_iter()
        .map(|s| (s.started_ms, view(&state, s, &profiles, &works, &pictures, &home, &names)))
        .chain(watching.into_iter().map(|s| (s.started_ms, live_view(&state, s, &profiles, &home, &names))))
        .collect();
    items.sort_by_key(|item| std::cmp::Reverse(item.0));
    let items = items.into_iter().map(|(_, item)| item).collect();
    Json(ActivitySessions { items, totals }).into_response()
}

/// How many play sessions the caller may see: what `GET
/// /activity/sessions` lists, counted alone, for the sidebar's count.
#[utoipa::path(
    get,
    path = "/activity/sessions/count",
    operation_id = "count_activity_sessions",
    tag = "activity",
    responses(
        (status = 200, description = "How many", body = ActivitySessionsCount),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn sessions_count(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    if let Err(err) = state.accounts.administration_held(&viewer) {
        return error(err);
    }
    let mut playing = state.playback.get().map(playback::Playback::live_profiles).unwrap_or_default();
    playing.extend(state.tuning.get().map(live::tuning::Tuning::activity_profiles).unwrap_or_default());
    // Asked every minute by each open page, and mostly nothing plays: the
    // household is read only when something does.
    if playing.is_empty() {
        return Json(ActivitySessionsCount { count: 0 }).into_response();
    }
    let profiles = match state.accounts.activity_profiles(&viewer).await {
        Ok(profiles) => by_id(profiles),
        Err(err) => return error(err),
    };
    let count = playing.iter().filter(|profile| profiles.contains_key(profile)).count() as u64;
    Json(ActivitySessionsCount { count }).into_response()
}

/// The most clients [`sending`] lists, the busiest first.
const SENDING_AT_MOST: usize = 50;

/// Who Bosh is sending to now, the busiest first.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivitySending {
    /// The busiest 50 at most.
    items: Vec<SendingTo>,
    /// How many clients, past the items too: the shared line, of clients
    /// past the most counted apart, counts each of them.
    clients: u64,
    /// How fast in all, in kbps: past the items too.
    kbps: u64,
}

/// A client Bosh is sending to, and how fast.
#[derive(Serialize, ToSchema)]
pub(crate) struct SendingTo {
    /// The profile its sign-in named; null for what came with none (the
    /// web client's files, a sign-in page), which counts for the profile
    /// signed in at its address when there is one.
    profile: Option<ActivityProfile>,
    /// Its device, when its sign-in named one.
    device: Option<ActivityDevice>,
    /// Where it is; null for the clients past the most counted apart,
    /// which share one line.
    address: Option<String>,
    /// Whether it's on the home network; null for the shared line, which
    /// can be both.
    home: Option<bool>,
    /// Where its address is (ops.md#places-for-addresses); null for the
    /// shared line.
    place: Option<PlaceView>,
    /// What it's sent now, in kbps: over the last 10 seconds.
    kbps: u64,
    /// For the shared line, how many clients it is; none for any other,
    /// which is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    clients: Option<u64>,
}

/// Who Bosh is sending to now (web.md#activity), the busiest first, 50 at
/// most: each profile and device, or address with no sign-in, and how fast
/// over the last 10 seconds. What's counted is every answer's body, the
/// Jellyfin-compatible API's too. The caller sees the profiles Activity
/// shows them, and the clients with no sign-in.
#[utoipa::path(
    get,
    path = "/activity/sending",
    operation_id = "list_activity_sending",
    tag = "activity",
    responses(
        (status = 200, description = "Who Bosh is sending to", body = ActivitySending),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn sending(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let profiles = match state.accounts.activity_profiles(&viewer).await {
        Ok(profiles) => by_id(profiles),
        Err(err) => return error(err),
    };
    let sending = state.machine.get().map(playback::Machine::sending).unwrap_or_default();
    let home = crate::places::home(&state);
    let named = sending.iter().filter(|s| s.client.device.as_ref().is_some_and(|d| d.account_device.is_some()));
    let accounts = named.filter_map(|s| account_of(&profiles, s.client.profile?)).collect();
    let names = Names::read(&state, viewer.account, accounts).await;
    let all: Vec<SendingTo> = sending
        .into_iter()
        .filter_map(|s| {
            let profile = match s.client.profile {
                Some(id) => Some(profile_view(profiles.get(&id)?)),
                None => None,
            };
            // The clients past those counted apart share one line.
            let shared = s.client == playback::traffic::Client::default();
            let whose = s.client.profile;
            Some(SendingTo {
                profile,
                home: counts_home(s.client.path_home, s.client.address, &home),
                device: s.client.device.map(|d| ActivityDevice {
                    kind: device_kind(d.kind),
                    name: names.of(whose.and_then(|id| account_of(&profiles, id)), d.kind, d.account_device, d.name),
                    app: d.app,
                    user_agent: d.user_agent,
                    cast_by: None,
                }),
                place: s.client.address.map(|a| place_of_ip(&state, s.client.path_home, a.to_canonical())),
                address: s.client.address.map(|a| a.to_canonical().to_string()),
                // Up: a client sent anything is never at 0.
                kbps: s.rate.saturating_mul(8).div_ceil(1000),
                clients: shared.then_some(s.clients),
            })
        })
        .collect();
    let clients = all.iter().map(|s| s.clients.unwrap_or(1)).sum();
    let kbps = all.iter().map(|s| s.kbps).sum();
    let items = all.into_iter().take(SENDING_AT_MOST).collect();
    Json(ActivitySending { items, clients, kbps }).into_response()
}

/// The queue of converted downloads the caller may see, the oldest asked
/// first.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityDownloads {
    items: Vec<ActivityDownload>,
    /// What converted downloads' files take on the server now, in bytes;
    /// null where it can't be read.
    in_use_bytes: Option<u64>,
    /// What they may take there (Settings → Playback's space for
    /// downloads), in bytes; null where the server has no playback.
    budget_bytes: Option<u64>,
}

/// How many play sessions there are.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivitySessionsCount {
    /// As many as `GET /activity/sessions` lists.
    count: u64,
}

/// How many converted downloads are in the queue.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityDownloadsCount {
    /// As many as `GET /activity/downloads` lists.
    count: u64,
}

/// A converted download in the queue (playback.md#converted-downloads).
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityDownload {
    id: Uuid,
    profile: ActivityProfile,
    work: Uuid,
    /// The work's title.
    title: String,
    /// For an episode, its show's title.
    #[serde(skip_serializing_if = "Option::is_none")]
    show: Option<String>,
    /// The work's picture: its backdrop, else its poster.
    picture: Option<PictureInfo>,
    /// The device it's for, or that took it; null for any of the account's
    /// devices, not yet taken.
    device: Option<ActivityDownloadDevice>,
    size: DownloadSize,
    /// One that holds something on the server: `queued`, `converting`,
    /// `ready`, `collecting` or `waiting`.
    state: DownloadState,
    /// Of its conversion, 0 to 1, while converting.
    progress: Option<f64>,
    /// About how long its conversion has left, in milliseconds, at the
    /// rate it has gone since it first reported progress; null until
    /// that's known (it has come 1% more).
    left_ms: Option<i64>,
    /// The file's size in bytes, once made.
    bytes: Option<u64>,
    /// How far its device has fetched, in bytes, while collecting.
    fetched_bytes: Option<u64>,
    /// When it was asked for (RFC 3339).
    asked: String,
    /// When its file was ready for it (RFC 3339); null until then.
    ready: Option<String>,
}

/// A device that keeps downloads.
#[derive(Serialize, ToSchema)]
pub(crate) struct ActivityDownloadDevice {
    id: Uuid,
    /// As the person sees it: the name chosen for it, else its own
    /// ("iPhone · Bosh app").
    name: String,
    /// When it was last seen (RFC 3339): tells two of one name apart.
    seen: String,
}

/// The queue of converted downloads (playback.md#converted-downloads):
/// every one that holds something on the server, the oldest asked first,
/// with who asked, what, for which device, its state and how far it got.
/// The caller sees the profiles Activity shows them.
#[utoipa::path(
    get,
    path = "/activity/downloads",
    operation_id = "list_activity_downloads",
    tag = "activity",
    responses(
        (status = 200, description = "The queue", body = ActivityDownloads),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn downloads(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let profiles = match state.accounts.activity_profiles(&viewer).await {
        Ok(profiles) => by_id(profiles),
        Err(err) => return error(err),
    };
    let budget_bytes = state.playback.get().map(|p| p.settings().conversions_budget());
    let Some(downloads) = state.downloads.get() else {
        return Json(ActivityDownloads { items: Vec::new(), in_use_bytes: None, budget_bytes }).into_response();
    };
    let seen: Vec<Uuid> = profiles.keys().copied().collect();
    let queue = match downloads.queue(&seen).await {
        Ok(queue) => queue,
        Err(err) => return unreadable(err),
    };
    let works: Vec<Uuid> = queue.iter().map(|d| d.work).collect::<HashSet<_>>().into_iter().collect();
    let (pictures, in_use_bytes) =
        tokio::join!(first_pictures(&state, &works, ["backdrop", "poster"]), crate::settings::in_use(&state));
    let items = queue
        .into_iter()
        .filter_map(|d| {
            Some(ActivityDownload {
                id: d.id,
                profile: profile_view(profiles.get(&d.profile)?),
                work: d.work,
                title: d.title,
                show: d.show,
                picture: pictures.get(&d.work).map(|p| PictureInfo::new(d.work, p.clone())),
                device: d.device.map(|(id, name, seen)| ActivityDownloadDevice { id, name, seen: rfc3339(seen) }),
                size: DownloadSize::of(d.size),
                state: DownloadState::of(d.state),
                progress: d.progress,
                left_ms: d.left_ms,
                bytes: d.bytes,
                fetched_bytes: d.fetched,
                asked: rfc3339(d.asked),
                ready: d.ready.map(rfc3339),
            })
        })
        .collect();
    Json(ActivityDownloads { items, in_use_bytes, budget_bytes }).into_response()
}

/// How many converted downloads are in the queue: what `GET
/// /activity/downloads` lists, counted alone, for its tab.
#[utoipa::path(
    get,
    path = "/activity/downloads/count",
    operation_id = "count_activity_downloads",
    tag = "activity",
    responses(
        (status = 200, description = "How many", body = ActivityDownloadsCount),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn downloads_count(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let profiles = match state.accounts.activity_profiles(&viewer).await {
        Ok(profiles) => profiles,
        Err(err) => return error(err),
    };
    let Some(downloads) = state.downloads.get() else {
        return Json(ActivityDownloadsCount { count: 0 }).into_response();
    };
    let seen: Vec<Uuid> = profiles.iter().map(|p| p.id).collect();
    match downloads.queue_count(&seen).await {
        Ok(count) => Json(ActivityDownloadsCount { count }).into_response(),
        Err(err) => unreadable(err),
    }
}

fn device_kind(kind: ClientKind) -> DeviceKind {
    match kind {
        ClientKind::Browser => DeviceKind::Browser,
        ClientKind::Jellyfin => DeviceKind::Jellyfin,
        ClientKind::Cast => DeviceKind::Cast,
        ClientKind::AirPlay => DeviceKind::Airplay,
    }
}

/// The names people gave the devices that play, as they are now
/// (playback.md#an-accounts-devices).
pub(crate) struct Names {
    /// The account they're shown to.
    viewer: Uuid,
    /// Each account's, by the device's id and whether it's an app's: a
    /// browser saying an app's id never goes by its name.
    /// None for an account whose devices can't be read now.
    chosen: HashMap<Uuid, HashMap<(Uuid, bool), String>>,
}

impl Names {
    /// Those of `accounts`, to show to `viewer`'s.
    pub(crate) async fn read(state: &AppState, viewer: Uuid, accounts: HashSet<Uuid>) -> Self {
        let mut names = Self { viewer, chosen: HashMap::new() };
        let Some(downloads) = state.downloads.get() else { return names };
        for account in accounts {
            match downloads.chosen_names(account).await {
                Ok(chosen) => drop(names.chosen.insert(account, chosen)),
                Err(err) => tracing::warn!("an account's devices' names can't be read: {err}"),
            }
        }
        names
    }

    /// What `account`'s `device` is called: the name the person gave it, as
    /// it is now, else `said`, its own; none for a browser not named. The
    /// name given an app's device is its account's alone to see.
    pub(crate) fn of(
        &self,
        account: Option<Uuid>,
        kind: ClientKind,
        device: Option<Uuid>,
        said: String,
    ) -> Option<String> {
        let account = account.filter(|account| kind == ClientKind::Browser || *account == self.viewer);
        let read = account.and_then(|account| self.chosen.get(&account)).zip(device);
        let name = match read.map(|(chosen, device)| chosen.get(&(device, kind != ClientKind::Browser))) {
            Some(Some(chosen)) => chosen.clone(),
            // `said` is the name it had as it started.
            Some(None) if kind == ClientKind::Browser => String::new(),
            _ => said,
        };
        Some(name).filter(|n| !n.is_empty())
    }
}

/// The account `profile`, one of `profiles`, is of.
fn account_of(profiles: &HashMap<Uuid, Profile>, profile: Uuid) -> Option<Uuid> {
    profiles.get(&profile).map(|p| p.account)
}

fn by_id(profiles: Vec<Profile>) -> HashMap<Uuid, Profile> {
    profiles.into_iter().map(|p| (p.id, p)).collect()
}

fn profile_view(p: &Profile) -> ActivityProfile {
    ActivityProfile { id: p.id, name: p.name.clone(), picture: picture_address(p.id, p.picture) }
}

/// Each work's picture for its card: its backdrop, or its still, or its
/// show's backdrop.
async fn pictures(state: &AppState, works: &HashMap<Uuid, ActivityWork>) -> HashMap<Uuid, String> {
    let mut ids: Vec<Uuid> = works.keys().copied().collect();
    ids.extend(works.values().filter_map(|w| w.root.as_ref().map(|(id, _)| *id)));
    let found = first_pictures(state, &ids, ["backdrop", "thumb"]).await;
    works
        .values()
        .filter_map(|w| {
            let own = found.get(&w.id).map(|p| (w.id, p));
            let show = w.root.as_ref().and_then(|(id, _)| found.get(id).map(|p| (*id, p)));
            own.or(show).map(|(at, p)| (w.id, work_address(at, p)))
        })
        .collect()
}

/// Each of `works`' chosen picture of the first of `kinds` it has, the
/// kinds read together.
async fn first_pictures(state: &AppState, works: &[Uuid], kinds: [&str; 2]) -> HashMap<Uuid, catalog::Picture> {
    let catalog = &state.catalog;
    let (first, second) =
        tokio::join!(catalog.chosen_pictures(works, kinds[0]), catalog.chosen_pictures(works, kinds[1]));
    let mut found = HashMap::new();
    for read in [first, second] {
        match read {
            Ok(pictures) => {
                for (id, picture) in pictures {
                    found.entry(id).or_insert(picture);
                }
            }
            Err(err) => tracing::warn!("Activity can't read works' pictures: {err}"),
        }
    }
    found
}

fn totals(live: &[Live], home: &places::Home) -> ActivityTotals {
    let mut t = ActivityTotals::default();
    for s in live {
        t.playing += 1;
        if s.state == PlayState::Paused {
            t.paused += 1;
        }
        let kbps = u64::from(s.kbps.unwrap_or(0));
        t.kbps += kbps;
        if counts_home(s.client.path_home, s.address, home) == Some(false) {
            t.away_kbps += kbps;
        }
        if s.method.is_stream() {
            t.transcoder += 1;
        }
        if s.method.converts_video() {
            t.converting_video += 1;
        }
    }
    t
}

fn add_live_totals(t: &mut ActivityTotals, watching: &[LiveSession], home: &places::Home) {
    for s in watching {
        t.playing += 1;
        if s.state == PlayState::Paused {
            t.paused += 1;
        }
        let kbps = if s.state == PlayState::Paused { 0 } else { u64::from(s.kbps.unwrap_or(0)) };
        t.kbps += kbps;
        if counts_home(s.client.path_home, s.address, home) == Some(false) {
            t.away_kbps += kbps;
        }
        if s.delivery == Delivery::Hls {
            t.transcoder += 1;
        }
    }
}

/// A live session, as Activity's card shows it: the channel stands for
/// the work and the copy.
fn live_view(
    state: &AppState,
    s: LiveSession,
    profiles: &HashMap<Uuid, Profile>,
    home: &places::Home,
    names: &Names,
) -> ActivitySession {
    let profile = profiles
        .get(&s.profile)
        .map_or_else(|| ActivityProfile { id: s.profile, name: String::new(), picture: None }, profile_view);
    let client = s.client;
    // Where it plays in the program on now.
    let (position_ms, duration_ms) = match &s.now {
        Some(program) => {
            ((s.at_ms - program.start).clamp(0, program.stop - program.start), Some(program.stop - program.start))
        }
        None => (0, None),
    };
    ActivitySession {
        id: s.id,
        profile,
        device: ActivityDevice {
            kind: device_kind(client.kind),
            name: names.of(account_of(profiles, s.profile), client.kind, client.account_device, client.device),
            app: client.app,
            user_agent: client.user_agent,
            cast_by: client.cast_by.and_then(|id| profiles.get(&id)).map(profile_view),
        },
        work: ActivityWorkView {
            id: s.channel.id,
            kind: "live".to_owned(),
            title: s.now.as_ref().map_or_else(|| s.channel.name.clone(), |p| p.title.clone()),
            year: None,
            show: None,
            season: None,
            episode: None,
            last_episode: None,
            library: None,
            picture: Some(format!("/api/v1/live/channels/{}/logo", s.channel.id)),
        },
        position_ms,
        duration_ms,
        state: match s.state {
            PlayState::Playing => ActivityState::Playing,
            PlayState::Paused => ActivityState::Paused,
            PlayState::Buffering | PlayState::Stopped => ActivityState::Buffering,
        },
        started: rfc3339(s.started_ms),
        home: counts_home(client.path_home, s.address, home),
        address: s.address.map(|a| a.to_string()),
        place: s.address.map(|a| place_of_ip(state, client.path_home, a)),
        method: match s.delivery {
            Delivery::Ts => PlayMethod::Direct,
            Delivery::Hls => PlayMethod::Remux,
        },
        reasons: Vec::new(),
        output: None,
        quality: ActivityQuality { chosen: QualityName::Original, playing: QualityName::Original },
        copy: ActivityCopy { id: s.channel.id, source: None },
        kbps: if s.state == PlayState::Paused { Some(0) } else { s.kbps },
        channel: Some(ActivityChannel {
            id: s.channel.id,
            name: s.channel.name,
            number: s.channel.number,
            program: s.now.map(|p| p.title),
            small: s.small,
            behind_ms: s.behind_ms,
        }),
    }
}

fn view(
    state: &AppState,
    s: Live,
    profiles: &HashMap<Uuid, Profile>,
    works: &HashMap<Uuid, ActivityWork>,
    pictures: &HashMap<Uuid, String>,
    home: &places::Home,
    names: &Names,
) -> ActivitySession {
    let profile = profiles
        .get(&s.profile)
        .map_or_else(|| ActivityProfile { id: s.profile, name: String::new(), picture: None }, profile_view);
    let work = works.get(&s.work);
    let episode = work.is_some_and(|w| w.kind == "episode");
    let client = s.client;
    ActivitySession {
        id: s.id,
        profile,
        device: ActivityDevice {
            kind: device_kind(client.kind),
            name: names.of(account_of(profiles, s.profile), client.kind, client.account_device, client.device),
            app: client.app,
            user_agent: client.user_agent,
            cast_by: client.cast_by.and_then(|id| profiles.get(&id)).map(profile_view),
        },
        work: ActivityWorkView {
            id: s.work,
            kind: work.map_or_else(String::new, |w| w.kind.clone()),
            title: work.map_or_else(String::new, |w| w.title.clone()),
            year: work.and_then(|w| w.year),
            show: work.filter(|_| episode).and_then(|w| w.root.as_ref().map(|(_, title)| title.clone())),
            season: work.filter(|_| episode).and_then(|w| w.parent_index),
            episode: work.filter(|_| episode).and_then(|w| w.index),
            last_episode: work.and_then(|w| w.last_index),
            library: work.and_then(|w| w.library.as_ref().map(|(_, name)| name.clone())),
            picture: pictures.get(&s.work).cloned(),
        },
        position_ms: s.position_ms,
        duration_ms: s.duration_ms,
        state: match s.state {
            PlayState::Playing => ActivityState::Playing,
            PlayState::Paused => ActivityState::Paused,
            // Stopped ones aren't live: a buffering one is the nearest.
            PlayState::Buffering | PlayState::Stopped => ActivityState::Buffering,
        },
        started: rfc3339(s.started_ms),
        home: counts_home(client.path_home, s.address, home),
        address: s.address.map(|a| a.to_string()),
        place: s.address.map(|a| place_of_ip(state, client.path_home, a)),
        method: PlayMethod::of(s.method),
        reasons: s.reasons.iter().map(|r| r.as_str().to_owned()).collect(),
        output: s.output.as_ref().map(OutputAnswer::from),
        quality: ActivityQuality { chosen: QualityName::of(s.chosen), playing: QualityName::fixed(s.playing) },
        copy: ActivityCopy { id: s.copy, source: s.source.as_ref().map(SourceView::from) },
        kbps: s.kbps,
        channel: None,
    }
}

/// How a session is stopped.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct StopBody {
    /// A message the player shows as it stops: plain text (never HTML or
    /// Markdown), 200 characters at most, its control and direction
    /// characters taken out. A cast device shows none.
    #[serde(default)]
    message: Option<String>,
}

/// Stops a play session, with an optional message its player shows as it
/// stops ("Simon stopped this: Time for bed."); a Jellyfin app gets it as
/// Jellyfin's message where the app shows messages, then the stop. A
/// session the caller can't see answers as not there.
#[utoipa::path(
    post,
    path = "/activity/sessions/{id}/stop",
    operation_id = "stop_activity_session",
    tag = "activity",
    params(("id" = Uuid, Path, description = "The session")),
    request_body = StopBody,
    responses(
        (status = 204, description = "Stopped"),
        (status = 400, description = "The body isn't a stop", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 404, description = "No such session, or one the caller doesn't see", body = ApiError),
        (status = 422, description = "The message is longer than 200 characters", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn stop(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    body: Bytes,
) -> Response {
    let viewer = take!(session(&state, &headers).await);
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    // No body is no message.
    let body = if body.iter().all(u8::is_ascii_whitespace) {
        StopBody::default()
    } else {
        match serde_json::from_slice::<StopBody>(&body) {
            Ok(body) => body,
            Err(_) => return ApiError::new(ErrorCode::BadRequest, "activity.notAStop").into_response(),
        }
    };
    if body.message.as_ref().is_some_and(|m| m.chars().count() > playback::STOP_MESSAGE_AT_MOST) {
        return ApiError::invalid("message", "activity.messageTooLong").into_response();
    }
    // Administration confirmed is checked first; it's extended only once
    // a stop is made, as the queue's changes are.
    if let Err(err) = state.accounts.administration_held(&viewer) {
        return error(err);
    }
    let profiles = match state.accounts.activity_profiles(&viewer).await {
        Ok(profiles) => by_id(profiles),
        Err(err) => return error(err),
    };
    let by = profiles.get(&viewer.profile).map_or_else(String::new, |p| p.name.clone());
    // A live session: its player says the message.
    if let Some(tuning) = state.tuning.get()
        && tuning.activity().await.iter().any(|s| s.id == id && profiles.contains_key(&s.profile))
    {
        let message = body.message.as_deref().and_then(playback::clean_message);
        return if tuning.stop(id, StopNote { by, message }) {
            used(&state, &viewer).await;
            StatusCode::NO_CONTENT.into_response()
        } else {
            ApiError::not_found().into_response()
        };
    }
    let Some(playback) = state.playback.get() else {
        return ApiError::not_found().into_response();
    };
    let Some(live) = playback.live().into_iter().find(|s| s.id == id && profiles.contains_key(&s.profile)) else {
        return ApiError::not_found().into_response();
    };
    // A cast device can't show a message: it stops without one.
    let message = body
        .message
        .as_deref()
        .and_then(playback::clean_message)
        .filter(|_| !matches!(live.client.kind, ClientKind::Cast | ClientKind::AirPlay));
    if playback.stop(id, StopNote { by, message }).await {
        used(&state, &viewer).await;
        StatusCode::NO_CONTENT.into_response()
    } else {
        ApiError::not_found().into_response()
    }
}

/// A stop made is use: it extends administration, as the list doesn't.
/// The stop stands if that can't be written.
async fn used(state: &AppState, viewer: &accounts::SessionViewer) {
    if let Err(err) = state.accounts.administration(viewer).await {
        tracing::warn!("a stop's use of administration can't be kept: {err}");
    }
}

/// The administrators who see `profile` in Activity, as an event's
/// audience; `None` for a profile deleted meanwhile, or one that can't be
/// read, which no one is told of.
pub(crate) async fn audience_of(accounts: &accounts::Accounts, profile: Uuid) -> Option<Audience> {
    match accounts.activity_audience(profile).await {
        Ok(audience) => Some(Audience::Activity { account: audience.account, guarded: audience.guarded }),
        Err(accounts::AccountsError::NotFound) => None,
        Err(err) => {
            tracing::warn!("Activity can't tell who sees a profile: {err}");
            None
        }
    }
}

/// Publishes playback's changes as Activity's events, until they end: each
/// to the administrators who see the session, as it's made; and a stop to
/// the profile whose session it was, so its player says so.
pub(crate) async fn send_changes(
    mut changes: tokio::sync::broadcast::Receiver<LiveChange>,
    accounts: accounts::Accounts,
    hub: Hub,
) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let change = match changes.recv().await {
            Ok(change) => change,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        if let LiveChange::Stopped { session, profile, note } = &change {
            let mut data = serde_json::Map::new();
            data.insert("session".into(), session.to_string().into());
            data.insert("by".into(), note.by.clone().into());
            data.insert("message".into(), note.message.clone().into());
            hub.publish(Event::new(EventType::PlaybackStopped, Audience::Profile(*profile), data));
            // Its Ended follows, which Activity hears.
            continue;
        }
        let Some(audience) = audience_of(&accounts, change.profile()).await else { continue };
        let kind = match change {
            LiveChange::Started { .. } => "started",
            LiveChange::Changed { .. } => "changed",
            LiveChange::Ended { .. } => "ended",
            // Skipped above: its Ended follows.
            LiveChange::Stopped { .. } => continue,
        };
        hub.publish(session_event(change.session(), kind, audience));
    }
}

fn session_event(session: Uuid, change: &str, audience: Audience) -> Event {
    let mut data = serde_json::Map::new();
    data.insert("session".into(), session.to_string().into());
    data.insert("change".into(), change.into());
    Event::new(EventType::ActivitySession, audience, data)
}

/// Tells Activity that what plays on `account`'s `device`, renamed or
/// removed, changed: it's shown by its name as it is now.
pub(crate) async fn device_renamed(state: &AppState, account: Uuid, device: Uuid) {
    let on_it = |client: &playback::Client| client.account_device == Some(device);
    let mut playing: Vec<(Uuid, Uuid)> = Vec::new();
    if let Some(playback) = state.playback.get() {
        playing.extend(playback.live().iter().filter(|s| on_it(&s.client)).map(|s| (s.id, s.profile)));
    }
    if let Some(tuning) = state.tuning.get() {
        playing.extend(tuning.activity().await.iter().filter(|s| on_it(&s.client)).map(|s| (s.id, s.profile)));
    }
    for (session, profile) in playing {
        let Some(audience) = audience_of(&state.accounts, profile).await else { continue };
        // Another account's browser can have the same id.
        if matches!(audience, Audience::Activity { account: theirs, .. } if theirs == account) {
            state.hub.publish(session_event(session, "changed", audience));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_count_only_what_is_listed() {
        assert_eq!(totals(&[], &places::Home::default()), ActivityTotals::default());
    }
}
