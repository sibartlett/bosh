//! Libraries ([catalog.md](../../../specs/catalog.md#libraries)): listing
//! them, and for administrators adding and removing them, with the folders
//! on the server's computer to choose from.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{CatalogError, Follows, LibraryChange, LibraryDetail, LocationFacts, NewLibrary, NewLocation};
use context::time::rfc3339;
use i18n::Text;
use serde::{Deserialize, Serialize};
use sources_api::{EntryKind, SourceError, SourcePath};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::artwork::{LogoTone, PictureInfo};
use crate::error::{ApiError, ErrorCode};
use crate::events::Event;
use crate::paging;
use crate::settings::present;
use crate::{AppState, Viewer};

/// A library, as a list shows it.
#[derive(Serialize, ToSchema)]
pub(crate) struct LibraryInfo {
    id: Uuid,
    name: String,
    /// `movies`, `shows`, `music`, `audiobooks`, `podcasts` or `videos`.
    kind: String,
    /// The profile hides it from its Home and navigation; it's still open
    /// to search and links.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    hidden: bool,
    /// How many works it has that the profile sees: those at its top
    /// (movies, shows, artists…), as its works' `total` counts them. Left
    /// out when they couldn't be counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    works: Option<i64>,
    /// Whether to reserve a Continue Watching shelf while Recommended loads.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume_layout: Option<bool>,
}

impl LibraryInfo {
    pub(crate) fn of(l: catalog::ProfileLibrary, works: Option<&HashMap<Uuid, i64>>) -> Self {
        let works = works.and_then(|w| w.get(&l.library.id).copied());
        Self {
            id: l.library.id,
            name: l.library.name,
            kind: l.library.kind,
            hidden: l.hidden,
            works,
            resume_layout: None,
        }
    }
}

/// How many works each of `libraries` has that `access` sees; none when
/// they can't be counted, so the list is served without them.
pub(crate) async fn work_counts(
    state: &AppState,
    access: &catalog::Access,
    libraries: &[Uuid],
) -> Option<HashMap<Uuid, i64>> {
    match state.catalog.library_work_counts(access, libraries).await {
        Ok(works) => Some(works),
        Err(err) => {
            tracing::warn!("the libraries' works can't be counted: {err}");
            None
        }
    }
}

/// The libraries, in the profile's order.
#[derive(Serialize, ToSchema)]
pub(crate) struct LibraryList {
    /// Kinds this server can scan, including when there are no libraries yet.
    scan_kinds: Vec<&'static str>,
    items: Vec<LibraryInfo>,
    /// Home excludes the profile's hidden libraries.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume_layout: Option<bool>,
}

/// A library with its settings, and for administrators its locations.
#[derive(Serialize, ToSchema)]
pub(crate) struct LibraryDetailInfo {
    id: Uuid,
    name: String,
    /// `movies`, `shows`, `music`, `audiobooks`, `podcasts` or `videos`.
    kind: String,
    /// The BCP 47 language its titles and summaries are fetched in.
    language: String,
    /// The ISO 3166 country its ratings and providers' regions follow.
    country: String,
    /// Whether its language follows the server's, taking the new one when
    /// that changes, rather than being set for it.
    language_follows: bool,
    /// Whether its country follows the server's.
    country_follows: bool,
    /// Where its files are; for administrators only.
    #[serde(skip_serializing_if = "Option::is_none")]
    locations: Option<Vec<LocationInfo>>,
    /// What's made from its files in the background, and the space it
    /// takes; for administrators only.
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<BackgroundInfo>,
}

/// A library's background work (scanning.md#background-work): which kinds
/// it gets, each saving on its own, and what's made for it.
#[derive(Serialize, ToSchema)]
pub(crate) struct BackgroundInfo {
    /// Seek previews; on for a new library of movies, shows or videos, and
    /// never for others. Turned off, what was made is kept until removed
    /// (`DELETE /libraries/{id}/background/previews`).
    previews: bool,
    /// Text subtitles read out ahead of their first use; on for a new
    /// library. Kept for when that work is built, as it isn't yet.
    subtitles: bool,
    /// Whether its `.strm` copies get background work too; off for a new
    /// library, as it reads whole streams. Not acted on yet: the
    /// transcoder makes seek previews only from files on disk.
    strm: bool,
    /// The bytes its files' seek previews take, each set once, measured.
    previews_bytes: i64,
}

/// A change to a library's background work: a switch not sent stays.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct BackgroundChangeRequest {
    previews: Option<bool>,
    subtitles: Option<bool>,
    strm: Option<bool>,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct LocationInfo {
    id: Uuid,
    /// The connection whose files these are: this computer, for a folder.
    connection: Uuid,
    /// A folder on this computer, or a root in the connection's store.
    root: String,
    /// Whether its files can be read now.
    reachable: bool,
    /// Since when it's been offline, where that's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    offline_since: Option<String>,
    /// Its files there now.
    files: i64,
    /// Its files a scan found gone that are still known: hidden, and
    /// removed after a day, unless they're held (`holding`).
    missing: i64,
    /// Whether missing files are held: all of them when its last scan found
    /// so many gone, or those of a drive mounted inside it that's away. They
    /// show as missing until they're back or forgotten (`/forget-missing`).
    holding: bool,
    /// When its last scan that read it to the end began; none before its
    /// first has.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_scanned: Option<String>,
    /// Whether it's watched for changes now (scanning.md#finding-changes);
    /// else it's walked on a schedule.
    watched: bool,
    /// How often it's walked whole: daily when watched, as a safety net,
    /// else every 6 hours.
    walk_every_hours: u64,
    /// Whether it's being scanned now.
    scanning: bool,
    /// Whether a scan of it is queued or under way: asked for, or due, and
    /// not ended. A scan waiting for its time, as a walk on a schedule
    /// does, isn't. It may be queued and not yet `scanning`. Null when the
    /// queue can't be read now, and it isn't being scanned.
    scan_queued: Option<bool>,
}

impl LocationInfo {
    fn new(
        state: &AppState,
        location: catalog::Location,
        facts: Option<&LocationFacts>,
        scan_queued: Option<bool>,
    ) -> Self {
        let watched = state.scans.get().is_some_and(|(_, watcher)| watcher.is_watched(location.id));
        let scanning = scanning(state, location.id);
        let walk = if watched { scan::watch::WALK_WATCHED } else { scan::watch::WALK_UNWATCHED };
        Self {
            id: location.id,
            connection: location.connection,
            root: location.root,
            reachable: location.reachable,
            offline_since: facts.and_then(|f| f.offline_since).filter(|_| !location.reachable).map(rfc3339),
            files: facts.map_or(0, |f| f.files),
            missing: facts.map_or(0, |f| f.missing),
            holding: facts.is_some_and(|f| f.holding),
            last_scanned: facts.and_then(|f| f.scanned_at).map(rfc3339),
            watched,
            walk_every_hours: walk.as_secs() / 3600,
            scanning,
            // Read apart: a scan may have begun between the two.
            scan_queued: if scanning { Some(true) } else { scan_queued },
        }
    }
}

/// Of `locations`, those with a scan queued or under way
/// ([`LocationInfo`]'s `scan_queued`). None, when the queue can't be read:
/// it's a hint, not worth failing what's asked for, and clients are told
/// it's unknown rather than that none is.
async fn scans_queued(state: &AppState, locations: &[Uuid]) -> Option<HashSet<Uuid>> {
    let subjects: Vec<String> = locations.iter().map(Uuid::to_string).collect();
    match state.jobs.due(scan::SCAN_LOCATION, &subjects).await {
        Ok(due) => Some(due.iter().filter_map(|subject| subject.parse().ok()).collect()),
        Err(err) => {
            tracing::warn!("the scans queued can't be read: {err}");
            None
        }
    }
}

/// How soon the scans waiting are read again when they couldn't be read.
const WAITS_READ_AGAIN: std::time::Duration = std::time::Duration::from_secs(60);
/// How soon a scan whose wait ran out is asked about again, when the queue
/// couldn't say it was due, and how many times: about a minute in all.
const UNSURE_AGAIN: std::time::Duration = std::time::Duration::from_secs(2);
const UNSURE_TRIES: u32 = 30;

/// The scans waiting for a later time (a retry, or a wait their scan
/// asked for), by location, with when each wait ends (by the clock's
/// `elapsed`), soonest first; None when the queue can't be read.
async fn scans_waiting(state: &AppState) -> Option<Vec<(Uuid, std::time::Duration)>> {
    match state.jobs.waits(scan::SCAN_LOCATION).await {
        Ok(waits) => {
            // A moment past the wait's end, so the queue, read then by its
            // own clock in whole milliseconds, finds it due.
            let now = state.context.clock().elapsed() + std::time::Duration::from_millis(10);
            Some(waits.into_iter().filter_map(|(subject, left)| Some((subject.parse().ok()?, now + left))).collect())
        }
        Err(err) => {
            tracing::warn!("the scans waiting can't be read: {err}");
            None
        }
    }
}

/// Sends `scan_queued` for each change to a location's scan in the queue,
/// and as a scan's wait runs out (the queue isn't written then), with
/// whether one is queued now, or null when that can't be read. It runs
/// as long as the server does: the queue it listens to lives as long.
pub(crate) async fn send_scans_queued(
    mut changes: tokio::sync::mpsc::UnboundedReceiver<jobs::QueueChange>,
    state: AppState,
) {
    let read = scans_waiting(&state).await;
    // Unread, the waits are read again in a while, as well as at the next
    // change.
    let mut unread = read.is_none();
    let mut waiting = read.unwrap_or_default();
    // Locations last told as queued, so a scan whose wait ran out and then
    // starts isn't told of twice.
    let mut announced = HashSet::new();
    // Scans whose wait ran out that the queue couldn't say were due then
    // (unread, or its clock behind this timer's), with the tries left:
    // asked again in a moment, and told once they're found due.
    let mut unsure: Vec<(Uuid, u32)> = Vec::new();
    loop {
        let left = waiting.first().map(|(_, at)| at.saturating_sub(state.context.clock().elapsed()));
        let mut ask_unsure = false;
        tokio::select! {
            change = changes.recv() => {
                let Some(change) = change else { return };
                if change.kind == scan::SCAN_LOCATION
                    && let Ok(location) = change.subject.parse::<Uuid>()
                {
                    // Told as it is now: no longer in doubt.
                    unsure.retain(|(l, _)| *l != location);
                    tell_scan_queued(&state, &mut announced, location, false).await;
                }
            }
            // A wait ran out: told below.
            () = tokio::time::sleep(left.unwrap_or_default()), if left.is_some() => {}
            () = tokio::time::sleep(WAITS_READ_AGAIN), if unread => {}
            () = tokio::time::sleep(UNSURE_AGAIN), if !unsure.is_empty() => ask_unsure = true,
        }
        if ask_unsure {
            let mut still = Vec::new();
            for (location, tries) in unsure.drain(..) {
                if tell_scan_queued(&state, &mut announced, location, true).await.is_none() && tries > 1 {
                    still.push((location, tries - 1));
                }
            }
            unsure = still;
        }
        // Every wait run out by now, however many ended together: each
        // scan due is told.
        let now = state.context.clock().elapsed();
        let ended = waiting.iter().take_while(|(_, at)| *at <= now).count();
        for (location, _) in waiting.drain(..ended) {
            if tell_scan_queued(&state, &mut announced, location, true).await != Some(true) {
                unsure.retain(|(l, _)| *l != location);
                unsure.push((location, UNSURE_TRIES));
            }
        }
        // A change may have set a wait, or ended one; unread, those known
        // are kept.
        match scans_waiting(&state).await {
            Some(read) => {
                waiting = read;
                unread = false;
            }
            None => unread = true,
        }
    }
}

/// Sends `scan_queued` for `location`, as its scan is in the queue now,
/// and returns what the queue said; `if_queued`, only once it says one is.
async fn tell_scan_queued(
    state: &AppState,
    announced: &mut HashSet<Uuid>,
    location: Uuid,
    if_queued: bool,
) -> Option<bool> {
    let scanning = scanning(state, location);
    let queued =
        if scanning { Some(true) } else { scans_queued(state, &[location]).await.map(|q| q.contains(&location)) };
    // The timer and the job starting can both observe the same due scan.
    if queued == Some(true) && announced.contains(&location) {
        return queued;
    }
    if if_queued && queued != Some(true) {
        return queued;
    }
    let library = match state.catalog.library_of_location(location).await {
        Ok(Some(library)) => library,
        // Removed meanwhile: `library_changed` said so.
        Ok(None) => return queued,
        Err(err) => {
            tracing::warn!(%location, "a scan's library can't be read: {err}");
            return queued;
        }
    };
    if queued == Some(true) {
        announced.insert(location);
    } else {
        announced.remove(&location);
    }
    state.hub.publish(Event::scan_queued(library, location, queued));
    queued
}

impl LibraryDetailInfo {
    /// `detail` as `viewer` sees it: with its locations' facts for an
    /// administrator.
    async fn read(state: &AppState, detail: LibraryDetail, viewer: Viewer) -> Result<Self, CatalogError> {
        let locations = if viewer.admin {
            let facts = state.catalog.location_facts(detail.library.id).await?;
            let ids: Vec<Uuid> = detail.locations.iter().map(|l| l.id).collect();
            let queued = scans_queued(state, &ids).await;
            Some(
                detail
                    .locations
                    .into_iter()
                    .map(|l| {
                        let of = facts.iter().find(|f| f.id == l.id);
                        let queued = queued.as_ref().map(|q| q.contains(&l.id));
                        LocationInfo::new(state, l, of, queued)
                    })
                    .collect(),
            )
        } else {
            None
        };
        let background = if viewer.admin {
            let switches = state.catalog.library_background(detail.library.id).await?.unwrap_or_default();
            let previews_bytes = state.catalog.library_previews_bytes(detail.library.id).await?;
            Some(BackgroundInfo {
                previews: switches.previews && can_have_previews(&detail.library.kind),
                subtitles: switches.subtitles,
                strm: switches.strm,
                previews_bytes,
            })
        } else {
            None
        };
        Ok(Self {
            id: detail.library.id,
            name: detail.library.name,
            kind: detail.library.kind,
            language: detail.language,
            country: detail.country,
            language_follows: detail.follows.language,
            country_follows: detail.follows.country,
            locations,
            background,
        })
    }
}

/// The libraries the profile sees, those its limits allow
/// (accounts.md#limits), in its own order (or the shared one), each saying
/// whether the profile hides it from Home and navigation.
#[utoipa::path(
    get,
    path = "/libraries",
    operation_id = "list_libraries",
    tag = "libraries",
    responses(
        (status = 200, description = "The libraries", body = LibraryList),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    listed(&state, &viewer, &effective).await
}

/// The libraries `viewer` sees, in its order, by its limits (`effective`).
async fn listed(state: &AppState, viewer: &Viewer, effective: &limits::Effective) -> Response {
    match state.catalog.profile_libraries(viewer.profile).await {
        Ok(libraries) => {
            let seen: Vec<_> = libraries.into_iter().filter(|l| effective.access.sees_library(l.library.id)).collect();
            if seen.is_empty() {
                return Json(LibraryList {
                    scan_kinds: scan::scanned_kinds().collect(),
                    items: Vec::new(),
                    resume_layout: None,
                })
                .into_response();
            }
            let ids: Vec<Uuid> = seen.iter().map(|l| l.library.id).collect();
            let (works, hints) = tokio::join!(
                work_counts(state, &effective.access, &ids),
                resume_hints(state, viewer.profile, &effective.access)
            );
            let mut resume_layout = Some(false);
            let items = seen
                .into_iter()
                .map(|l| {
                    let mut item = LibraryInfo::of(l, works.as_ref());
                    let hint = hints.get(&item.id).copied();
                    if !item.hidden && hint != Some(false) && resume_layout != Some(true) {
                        resume_layout = hint;
                    }
                    if matches!(item.kind.as_str(), "movies" | "shows" | "videos") {
                        item.resume_layout = hint;
                    }
                    item
                })
                .collect();
            Json(LibraryList { scan_kinds: scan::scanned_kinds().collect(), items, resume_layout }).into_response()
        }
        Err(err) => internal(&err),
    }
}

/// How long the libraries' answer waits for its resume hints.
const HINTS_WAIT: std::time::Duration = std::time::Duration::from_millis(100);

/// Which libraries have one of `profile`'s resume cards: one cached sample
/// across all of them. A slow one mustn't hold up navigation: it's left out,
/// the client keeps the layout it last saw, and it's read to the end beside
/// the answer, so the next one finds it kept.
async fn resume_hints(state: &AppState, profile: Uuid, access: &catalog::Access) -> HashMap<Uuid, bool> {
    let (catalog, access) = (state.catalog.clone(), access.clone());
    let reading = tokio::spawn(async move {
        catalog.resume_libraries(profile, &access, crate::works::CONTINUE_AT_MOST).await.unwrap_or_else(|err| {
            tracing::warn!("the libraries' resume hints can't be read: {err}");
            HashMap::new()
        })
    });
    match tokio::time::timeout(HINTS_WAIT, reading).await {
        Ok(Ok(hints)) => hints,
        Ok(Err(_)) | Err(_) => HashMap::new(),
    }
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct NewLibraryRequest {
    name: String,
    /// `movies`, `shows`, `music`, `audiobooks`, `podcasts` or `videos`.
    kind: String,
    /// The BCP 47 language for titles and summaries, set for it; if not
    /// sent, or null, the server's, which it follows.
    language: Option<String>,
    /// The ISO 3166 country for ratings and providers' regions, set for
    /// it; if not sent, or null, the server's, which it follows.
    country: Option<String>,
    /// At least one.
    locations: Vec<NewLocationRequest>,
}

#[derive(Deserialize, ToSchema)]
pub(crate) struct NewLocationRequest {
    /// A folder on this computer, as `/folders` gives it, or a root in the
    /// connection's store.
    root: String,
    /// The connection whose files these are; this computer if not sent.
    connection: Option<Uuid>,
}

/// Adds a library, last in the shared order. Each location's root must be
/// a folder the server can read now.
#[utoipa::path(
    post,
    path = "/libraries",
    operation_id = "add_library",
    tag = "libraries",
    request_body = NewLibraryRequest,
    responses(
        (status = 201, description = "Added", body = LibraryDetailInfo),
        (status = 400, description = "The body isn't a library", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "A field can't be used, or a folder can't be read; `details.fields` says which", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn add(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<NewLibraryRequest>, JsonRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "libraries.notALibrary").into_response();
    };
    let defaults = match state.catalog.defaults().await {
        Ok(defaults) => defaults,
        Err(err) => return internal(&err),
    };
    let follows = Follows { language: request.language.is_none(), country: request.country.is_none() };
    // The fields first, with the roots as sent, so a wrong name is said
    // before any folder is looked at.
    let mut new = NewLibrary {
        name: request.name,
        kind: request.kind,
        language: request.language.unwrap_or(defaults.language),
        country: request.country.unwrap_or(defaults.country),
        locations: request
            .locations
            .iter()
            .map(|l| NewLocation { connection: l.connection.unwrap_or_default(), root: l.root.clone() })
            .collect(),
    };
    if let Err(err) = new.check() {
        return internal(&err);
    }
    let mut locations = Vec::with_capacity(request.locations.len());
    for location in request.locations {
        match checked_location(&state, location).await {
            Ok(location) => locations.push(location),
            Err(response) => return *response,
        }
    }
    new.locations = locations;
    match state.catalog.add_library_following(new, follows).await {
        Ok(detail) => {
            publish(&state, detail.library.id);
            // Its first scan, as files just arrived, ahead of upkeep: it
            // fills in over the minutes after, and queues probing and
            // matching what it finds as it goes.
            let locations: Vec<Uuid> = detail.locations.iter().map(|l| l.id).collect();
            if let Err(err) = scan::queue(&state.jobs, &locations, jobs::Class::New).await {
                tracing::error!(library = %detail.library.id, "a new library's first scan can't be queued: {err}");
            }
            match LibraryDetailInfo::read(&state, detail, viewer).await {
                Ok(info) => (StatusCode::CREATED, Json(info)).into_response(),
                Err(err) => internal(&err),
            }
        }
        Err(err) => internal(&err),
    }
}

/// A location with its connection decided, once its root is a folder that
/// can be read.
async fn checked_location(state: &AppState, location: NewLocationRequest) -> Result<NewLocation, Box<Response>> {
    let connection = match location.connection {
        Some(id) => id,
        None => sources_local::this_computer(&state.connections).await.map_err(|err| {
            tracing::error!("this computer's connection can't be opened: {err}");
            Box::new(ApiError::new(ErrorCode::Internal, "libraries.thisComputerUnreachable").into_response())
        })?,
    };
    let Some(open) = state.connections.get(connection) else {
        let saved = state.connections.store().get(connection).await.ok().flatten();
        let why = match saved {
            Some(_) => "libraries.connectionNotOpen",
            None => "libraries.noSuchConnection",
        };
        return Err(Box::new(invalid("locations", why)));
    };
    let backend =
        sources_api::source_of(open.as_ref()).ok_or_else(|| Box::new(invalid("locations", "libraries.notASource")))?;
    let bad_root = || Box::new(invalid("locations", "libraries.wholePath"));
    let root = backend.root(&location.root).map_err(|_| bad_root())?;
    let source = backend.at(&root).map_err(|_| bad_root())?;
    match source.stat(&SourcePath::root()).await {
        Ok(Some(entry)) if entry.kind == EntryKind::Folder => Ok(NewLocation { connection, root }),
        Ok(_) | Err(SourceError::Offline(_)) => Err(Box::new(invalid("locations", "libraries.folderMissing"))),
        Err(err) => {
            tracing::warn!("a new location can't be read: {err}");
            Err(Box::new(invalid("locations", "libraries.folderUnreadable")))
        }
    }
}

/// One library.
#[utoipa::path(
    get,
    path = "/libraries/{id}",
    operation_id = "get_library",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 200, description = "The library", body = LibraryDetailInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    // A library the profile doesn't see answers as if there were none.
    take!(crate::profile_limits::effective_in(&state, &viewer, id).await);
    match state.catalog.library(id).await {
        Ok(Some(detail)) => match LibraryDetailInfo::read(&state, detail, viewer).await {
            Ok(info) => Json(info).into_response(),
            Err(err) => internal(&err),
        },
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// What changes in a library; a field not sent stays. Its kind stays what
/// it was made as.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct LibraryChangeRequest {
    /// 1 to 100 characters.
    name: Option<String>,
    /// The BCP 47 language for titles and summaries, set for it even if
    /// it's the server's; null follows the server's again.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    language: Option<Option<String>>,
    /// The ISO 3166 country for ratings and providers' regions, set for it
    /// even if it's the server's; null follows the server's again.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    country: Option<Option<String>>,
    /// Which kinds of background work it gets, each changed on its own.
    background: Option<BackgroundChangeRequest>,
    /// Gone: box sets aren't collections, and every movie library has
    /// them (catalog.md#box-sets). Sending it is `400`, naming it.
    #[serde(default, deserialize_with = "sent")]
    #[schema(ignore)]
    make_collections_from_tmdb: Option<serde_json::Value>,
}

/// A field that's there at all, null or not.
fn sent<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<serde_json::Value>, D::Error> {
    serde_json::Value::deserialize(deserializer).map(Some)
}

/// Whether a library of `kind` can have seek previews: videos only.
fn can_have_previews(kind: &str) -> bool {
    matches!(kind, "movies" | "shows" | "videos")
}

/// Changes a library's name, language or country. A language or country
/// that's set stays when the server's changes; one sent as null follows the
/// server's again. When either changes, what's waiting for a match in it is
/// looked up again in the background, and what's matched already. Its
/// background work's switches change too: one turned off stops that work
/// there and keeps what was made; turned on, its backlog is queued.
#[utoipa::path(
    patch,
    path = "/libraries/{id}",
    operation_id = "change_library",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id")),
    request_body = LibraryChangeRequest,
    responses(
        (status = 200, description = "Changed", body = LibraryDetailInfo),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
        (status = 422, description = "A field can't be used; `details.fields` says which", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<LibraryChangeRequest>, JsonRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "libraries.notAChange").into_response();
    };
    let looked_up_again = request.language.is_some() || request.country.is_some();
    let background = request.background.unwrap_or_default();
    let background = catalog::BackgroundChange {
        previews: background.previews,
        subtitles: background.subtitles,
        strm: background.strm,
    };
    // Checked before anything's written, so a refusal changes nothing.
    if request.make_collections_from_tmdb.is_some() {
        return ApiError::bad_field("make_collections_from_tmdb", "libraries.boxSetsAlways").into_response();
    }
    if background.previews == Some(true) {
        match state.catalog.library(id).await {
            Ok(Some(detail)) if !can_have_previews(&detail.library.kind) => {
                return invalid("background", "libraries.noPreviewsHere");
            }
            Ok(_) => {}
            Err(err) => return internal(&err),
        }
    }
    let change = LibraryChange { name: request.name, language: request.language, country: request.country };
    let changed = if change == LibraryChange::default() {
        // The switches alone: nothing else is touched.
        state.catalog.library(id).await.map(|found| found.map(|detail| (detail, false)))
    } else {
        state.catalog.change_library(id, change).await
    };
    let changed = match changed {
        Ok(Some((detail, moved))) if !background.is_empty() => {
            match state.catalog.set_library_background(id, background).await {
                Ok(_) => {
                    if background.previews == Some(true) {
                        queue_previews(&state).await;
                    }
                    Ok(Some((detail, moved)))
                }
                Err(err) => Err(err),
            }
        }
        other => other,
    };
    match changed {
        Ok(Some((detail, moved))) => {
            publish(&state, id);
            if looked_up_again {
                if let Err(err) = metadata::queue(&state.jobs, id, jobs::Class::Upkeep).await {
                    tracing::error!(library = %id, "matching in the library's language can't be queued: {err}");
                }
                // Only when they moved: it's every work in the library.
                if moved && let Err(err) = metadata::refresh::queue(&state.jobs, id).await {
                    tracing::error!(library = %id, "refreshing in the library's language can't be queued: {err}");
                }
            }
            match LibraryDetailInfo::read(&state, detail, viewer).await {
                Ok(info) => Json(info).into_response(),
                Err(err) => internal(&err),
            }
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// Adds a folder to a library, last, and scans it at once. Its root must
/// be a folder the server can read now.
#[utoipa::path(
    post,
    path = "/libraries/{id}/locations",
    operation_id = "add_location",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id")),
    request_body = NewLocationRequest,
    responses(
        (status = 201, description = "Added", body = LocationInfo),
        (status = 400, description = "The body isn't a location", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
        (status = 422, description = "The folder can't be used or read; `details.fields` says why", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn add_location(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<NewLocationRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "libraries.notALocation").into_response();
    };
    match state.catalog.library(id).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    let location = take!(checked_location(&state, request).await);
    match state.catalog.add_location(id, location).await {
        Ok(Some(location)) => {
            state.hub.publish(Event::library_files_changed(id));
            let queued = scan::queue(&state.jobs, &[location.id], jobs::Class::Waiting).await;
            if let Err(err) = &queued {
                tracing::error!(library = %id, "a new folder's first scan can't be queued: {err}");
            }
            let facts = LocationFacts {
                id: location.id,
                files: 0,
                scanned_at: None,
                offline_since: None,
                missing: 0,
                holding: false,
            };
            let info = LocationInfo::new(&state, location, Some(&facts), Some(queued.is_ok()));
            (StatusCode::CREATED, Json(info)).into_response()
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(CatalogError::Invalid { why, .. }) => invalid("locations", why),
        Err(err) => internal(&err),
    }
}

/// Takes a folder out of a library: its files leave the catalog, and
/// nothing is deleted from where they are. A library keeps at least one.
#[utoipa::path(
    delete,
    path = "/libraries/{id}/locations/{location}",
    operation_id = "remove_location",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The library's id"),
        ("location" = Uuid, Path, description = "The location's id"),
    ),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library or location", body = ApiError),
        (status = 409, description = "It's the library's last folder", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn remove_location(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path((id, location))) = ids else {
        return ApiError::not_found().into_response();
    };
    let shown = sharing(&state, id).await;
    match state.catalog.remove_location(id, location, &scan::names(&state.context)).await {
        Ok(true) => {
            publish_files_left(&state, &[id], &shown);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => ApiError::not_found().into_response(),
        Err(CatalogError::Invalid { .. }) => {
            ApiError::new(ErrorCode::Conflict, "catalog.invalid.keepsOneFolder").into_response()
        }
        Err(err) => internal(&err),
    }
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct LibraryOrderRequest {
    /// Every library's id, each once, in the order people see them.
    libraries: Vec<Uuid>,
}

/// Every library in the shared order, for administrators (Settings →
/// Libraries): the order people see them in until a profile sets its own,
/// whatever order the administrator's own profile keeps.
#[utoipa::path(
    get,
    path = "/libraries/order",
    operation_id = "get_library_order",
    tag = "libraries",
    responses(
        (status = 200, description = "The libraries, in the shared order", body = LibraryList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("manager_session"))),
)]
pub(crate) async fn shared_order(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    match state.catalog.libraries().await {
        Ok(libraries) => {
            let ids: Vec<Uuid> = libraries.iter().map(|l| l.id).collect();
            // An administrator has no limits: every work, as their own list
            // counts them.
            let works = work_counts(&state, &catalog::Access::everything(), &ids).await;
            let items = libraries
                .into_iter()
                .map(|l| {
                    let works = works.as_ref().and_then(|w| w.get(&l.id).copied());
                    LibraryInfo { id: l.id, name: l.name, kind: l.kind, hidden: false, works, resume_layout: None }
                })
                .collect();
            Json(LibraryList { scan_kinds: scan::scanned_kinds().collect(), items, resume_layout: None })
                .into_response()
        }
        Err(err) => internal(&err),
    }
}

/// Puts the libraries in the shared order: the order people see them in,
/// until a profile sets its own. Answers the libraries as `GET /libraries`
/// lists them for the administrator (in their own order, if they keep
/// one); Settings reads the shared order with `GET /libraries/order`.
#[utoipa::path(
    put,
    path = "/libraries/order",
    operation_id = "order_libraries",
    tag = "libraries",
    request_body = LibraryOrderRequest,
    responses(
        (status = 200, description = "The libraries, as the administrator's profile lists them", body = LibraryList),
        (status = 400, description = "The body isn't an order", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "It doesn't name every library once", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn order(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<LibraryOrderRequest>, JsonRejection>,
) -> Response {
    let viewer = take!(admin(&state, &headers).await);
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "libraries.notAnOrder").into_response();
    };
    if request.libraries.len() > LIBRARIES_AT_MOST {
        return invalid("libraries", "libraries.moreThanThereAre");
    }
    // What the answer needs is read before the order is saved, so a saved
    // order isn't answered as an error (#198).
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    match state.catalog.order_libraries(&request.libraries).await {
        Ok(()) => {
            for library in &request.libraries {
                publish(&state, *library);
            }
            listed(&state, &viewer, &effective).await
        }
        Err(CatalogError::Invalid { .. }) => invalid("libraries", "catalog.invalid.notEveryLibrary"),
        Err(err) => internal(&err),
    }
}

/// More libraries than an order may name.
pub(crate) const LIBRARIES_AT_MOST: usize = 1000;

/// Removes a library. Its files leave the catalog; nothing is deleted
/// from where they are.
#[utoipa::path(
    delete,
    path = "/libraries/{id}",
    operation_id = "remove_library",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let shown = sharing(&state, id).await;
    match state.catalog.remove_library(id, &scan::names(&state.context)).await {
        Ok(true) => {
            publish_files_left(&state, &[id], &shown);
            crate::requests::release_soon(&state).await;
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// Scans a library's locations now, ahead of other work: what changed in
/// its folders comes in over the next moments.
#[utoipa::path(
    post,
    path = "/libraries/{id}/scan",
    operation_id = "scan_library",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 202, description = "The scan is queued"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn scan(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let detail = match state.catalog.library(id).await {
        Ok(Some(detail)) => detail,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    let locations: Vec<Uuid> = detail.locations.iter().map(|l| l.id).collect();
    // A scan someone asks for tries again files that couldn't be probed
    // (scanning.md#errors); what it adds or changes it queues probing and
    // matching for itself.
    if let Err(err) = state.catalog.retry_failed_probes(&locations).await {
        tracing::error!(library = %id, "files that couldn't be probed can't be tried again: {err}");
    }
    // Not the request's failure: the schedule probes them within a minute.
    if let Err(err) = playback::probe::queue(&state.jobs, &locations, jobs::Class::Waiting).await {
        tracing::error!(library = %id, "a library's probes can't be queued: {err}");
    }
    match scan::queue(&state.jobs, &locations, jobs::Class::Waiting).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(err) => {
            tracing::error!(library = %id, "a scan can't be queued: {err}");
            ApiError::new(ErrorCode::Internal, "libraries.scanNotQueued").into_response()
        }
    }
}

/// How long a scan must have been reading before its time left is told.
const PACE_AFTER_MS: i64 = 10_000;

/// How far a library's scan has got (scanning.md#progress), and its files
/// past it.
#[derive(Serialize, ToSchema)]
pub(crate) struct ScanStatus {
    /// Whether one of its locations is being scanned now.
    scanning: bool,
    /// Whether a scan of one of its locations is queued or under way:
    /// asked for, or due, and not ended. A library scanned now is queued
    /// until every location's scan has ended, however many there are.
    /// Null when the queue can't be read now, and nothing is scanned.
    queued: Option<bool>,
    /// When the earliest scan running began.
    #[serde(skip_serializing_if = "Option::is_none")]
    started: Option<String>,
    /// Whether one of the scans running is its location's first: the
    /// library is filling, which Home says above its rows.
    first: bool,
    /// Whether every scan running has listed its files and counted those
    /// it has to read, so `found` and `to_read` are all there are.
    listed: bool,
    /// The scans running: the files found, those new or changed to read
    /// and read, and those in their copies, ready to play (all found, once
    /// done). For a profile whose limits hide works, only the files of
    /// works it sees, found and grouped alike: none to read, and
    /// `seconds_left` none, so nothing hints at what's hidden.
    found: u64,
    to_read: u64,
    read: u64,
    grouped: u64,
    /// About how long the scans running have left, once the pace can be
    /// told; none until then, or while nothing runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    seconds_left: Option<u64>,
    /// The library's files, and how many have got through identifying
    /// (matched, or waiting in Needs a match) and fetching.
    files: i64,
    identified: i64,
    fetched: i64,
}

/// How far a library's scan has got: its stages while it runs, with the
/// time left once the pace is known, and its files past the scan. A client
/// asks again every few seconds while the event stream says it runs.
#[utoipa::path(
    get,
    path = "/libraries/{id}/scan",
    operation_id = "get_library_scan",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 200, description = "Its scan", body = ScanStatus),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn scan_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let effective = take!(crate::profile_limits::effective_in(&state, &viewer, id).await);
    let locations: Vec<Uuid> = match state.catalog.library(id).await {
        Ok(Some(detail)) => detail.locations.iter().map(|l| l.id).collect(),
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    let queued = scans_queued(&state, &locations).await.map(|q| !q.is_empty());
    let counts = match state.catalog.library_counts(&effective.access, id).await {
        Ok(counts) => counts,
        Err(err) => return internal(&err),
    };
    let running: Vec<scan::ScanProgress> = state
        .scans
        .get()
        .map(|(scanner, _)| scanner.progress().into_iter().filter(|p| p.library == id).collect())
        .unwrap_or_default();
    let now = state.context.now_ms();
    // Read apart: a scan may have begun between the two.
    let queued = if running.is_empty() { queued } else { Some(true) };
    let status = ScanStatus { queued, ..status_of(&running, now, counts) };
    // A scan counts every file it finds, whatever work it turns out to be;
    // a profile whose limits hide works is told only of the files of
    // those it sees, so the counts hint at nothing hidden.
    let status = if effective.access.rules().is_empty() || !status.scanning { status } else { seen_only(status) };
    Json(status).into_response()
}

/// `status` as a profile whose limits hide works reads it: of the files
/// found and ready, those of the works it sees, which are all ready
/// (they're in copies); none to read, and no time left, which would come
/// from the rest. Whether the scans have listed everything says nothing of
/// what's hidden, and stays, so a client stops asking as it would.
fn seen_only(status: ScanStatus) -> ScanStatus {
    let files = u64::try_from(status.files).unwrap_or(0);
    ScanStatus { found: files, to_read: 0, read: 0, grouped: files, seconds_left: None, ..status }
}

/// The status `running` scans make at `now`, with the library's `counts`.
fn status_of(running: &[scan::ScanProgress], now: i64, counts: catalog::LibraryCounts) -> ScanStatus {
    let sum = |f: fn(&scan::ScanProgress) -> u64| running.iter().map(f).sum::<u64>();
    // Each scan's time left by its reading's pace: none until each has
    // read for long enough to tell.
    let mut left: Option<u64> = (!running.is_empty()).then_some(0);
    for p in running {
        let rest = p.to_read.saturating_sub(p.read);
        let this = match p.reading_since {
            _ if p.listed && rest == 0 => Some(0),
            Some(since) if p.listed && p.read > 0 && now.saturating_sub(since) >= PACE_AFTER_MS => {
                let spent = u64::try_from(now.saturating_sub(since)).unwrap_or(0);
                Some(rest.saturating_mul(spent) / p.read / 1000)
            }
            _ => None,
        };
        // Scans of a library's locations run side by side: the longest
        // is how long it has left.
        left = left.zip(this).map(|(a, b)| a.max(b));
    }
    ScanStatus {
        scanning: !running.is_empty(),
        queued: Some(false),
        started: running.iter().map(|p| p.started).min().map(rfc3339),
        first: running.iter().any(|p| p.first),
        listed: running.iter().all(|p| p.listed),
        found: sum(|p| p.found),
        to_read: sum(|p| p.to_read),
        read: sum(|p| p.read),
        grouped: sum(|p| p.grouped),
        seconds_left: left,
        files: counts.files,
        identified: counts.identified,
        fetched: counts.fetched,
    }
}

/// Scans one of a library's folders now, ahead of other work: "Check
/// again", for one that's offline.
#[utoipa::path(
    post,
    path = "/libraries/{id}/locations/{location}/scan",
    operation_id = "scan_location",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The library's id"),
        ("location" = Uuid, Path, description = "The location's id"),
    ),
    responses(
        (status = 202, description = "The scan is queued"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library or location", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn scan_location(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path((id, location))) = ids else {
        return ApiError::not_found().into_response();
    };
    match state.catalog.library(id).await {
        Ok(Some(detail)) if detail.locations.iter().any(|l| l.id == location) => {}
        Ok(_) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    // A scan asked for, as Scan now's: its files that couldn't be probed
    // are tried again.
    if let Err(err) = state.catalog.retry_failed_probes(&[location]).await {
        tracing::error!(%location, "files that couldn't be probed can't be tried again: {err}");
    }
    if let Err(err) = playback::probe::queue(&state.jobs, &[location], jobs::Class::Waiting).await {
        tracing::error!(%location, "a location's probes can't be queued: {err}");
    }
    match scan::queue(&state.jobs, &[location], jobs::Class::Waiting).await {
        Ok(()) => StatusCode::ACCEPTED.into_response(),
        Err(err) => {
            tracing::error!(%location, "a scan can't be queued: {err}");
            ApiError::new(ErrorCode::Internal, "libraries.scanNotQueued").into_response()
        }
    }
}

/// How many files were forgotten.
#[derive(Serialize, ToSchema)]
pub(crate) struct Forgotten {
    pub(crate) files: u64,
}

/// Forgets an offline folder's files: an administrator says they're gone
/// for good (scanning.md#finding-changes). Nothing on disk is touched. Its
/// copies go, and works with no other copy go as catalog.md#when-works-go
/// says; the folder stays in the library, and if it comes back its files
/// are scanned as new. Can't be undone.
#[utoipa::path(
    post,
    path = "/libraries/{id}/locations/{location}/forget",
    operation_id = "forget_location",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The library's id"),
        ("location" = Uuid, Path, description = "The location's id"),
    ),
    responses(
        (status = 200, description = "Forgotten", body = Forgotten),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library or location", body = ApiError),
        (status = 409, description = "The folder is online, or being scanned", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn forget_location(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path((id, location))) = ids else {
        return ApiError::not_found().into_response();
    };
    // A scan running holds the files it knows: they're forgotten once it's
    // done, if the folder is still offline then.
    if scanning(&state, location) {
        return ApiError::new(ErrorCode::Conflict, "libraries.folderBeingChecked").into_response();
    }
    let shown = sharing(&state, id).await;
    match state.catalog.forget_location(id, location, &scan::names(&state.context)).await {
        Ok(Some(files)) => {
            publish_files_left(&state, &[id], &shown);
            Json(Forgotten { files }).into_response()
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(CatalogError::Invalid { .. }) => {
            ApiError::new(ErrorCode::Conflict, "catalog.invalid.onlineFolder").into_response()
        }
        Err(err) => internal(&err),
    }
}

/// Forgets the missing files a scan of a folder held: so many were missing
/// at once that none was taken for gone, and an administrator says they
/// are (scanning.md#finding-changes). Only files a scan found gone are
/// forgotten, online or offline; nothing on disk is touched. Their copies
/// go, and works with no other copy go as catalog.md#when-works-go says.
/// Can't be undone.
#[utoipa::path(
    post,
    path = "/libraries/{id}/locations/{location}/forget-missing",
    operation_id = "forget_missing",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The library's id"),
        ("location" = Uuid, Path, description = "The location's id"),
    ),
    responses(
        (status = 200, description = "Forgotten", body = Forgotten),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library or location", body = ApiError),
        (status = 409, description = "The folder is being scanned", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn forget_missing(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Path((id, location))) = ids else {
        return ApiError::not_found().into_response();
    };
    if scanning(&state, location) {
        return ApiError::new(ErrorCode::Conflict, "libraries.folderBeingChecked").into_response();
    }
    let shown = sharing(&state, id).await;
    match state.catalog.forget_missing(id, location, &scan::names(&state.context)).await {
        Ok(Some(files)) => {
            publish_files_left(&state, &[id], &shown);
            Json(Forgotten { files }).into_response()
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct WorksQuery {
    /// title (default), year, released, added, audience_rating, critic_rating,
    /// content_rating, duration, times_watched, last_watched or random.
    sort: Option<String>,
    /// Reverse the primary sort.
    descending: Option<bool>,
    /// Inclusive letter, year or calendar date. Choose only one of from, before and after.
    from: Option<String>,
    /// The following page's previous cursor.
    before: Option<String>,
    /// 1 to 200; 50 if not sent.
    limit: Option<i64>,
    /// The `next` of the page before.
    after: Option<String>,
    /// Only works one of whose copies, in a library the profile sees,
    /// plays now.
    available: Option<bool>,
    /// Only works where the profile is so far: `not_started`, `started`
    /// or `watched`. A show's is its episodes' (those aired with a copy
    /// here, specials aside): watched once every one is.
    watch: Option<String>,
    /// Only works of this genre, as `GET /libraries/{id}/genres` names it.
    genre: Option<String>,
}

/// A page of a library's works.
#[derive(Serialize, ToSchema)]
pub(crate) struct WorkList {
    /// Number of matches before this page.
    start: usize,
    /// Pass as before to get the preceding page.
    #[serde(skip_serializing_if = "Option::is_none")]
    previous: Option<String>,
    items: Vec<WorkInfo>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every work in the library the profile sees (only those available,
    /// with `available`).
    total: i64,
}

/// Why none of a card's copies plays. A mixed title has both kinds.
#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum CardUnavailable {
    Missing,
    Offline,
    Mixed,
}

/// A work, as a list shows it.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct WorkInfo {
    pub(crate) id: Uuid,
    /// `movie`, `show`, `artist`, `book`, `podcast` or `video_group`.
    kind: String,
    title: String,
    year: Option<i64>,
    /// How many copies it has in the libraries the profile sees; for a
    /// show, how many of its episodes have one.
    copies: i64,
    /// A show's seasons, specials aside.
    #[serde(skip_serializing_if = "Option::is_none")]
    seasons: Option<i64>,
    /// Whether one of them plays now: its files are there, and can be read.
    /// A copy in a library the profile doesn't see never counts.
    available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    unavailable: Option<CardUnavailable>,
    /// `provider` once matched online, `unidentified` while it's titled
    /// as its files' names say, or `owners_own`.
    origin: String,
    /// Its title in its own language, once matched.
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// Its providers' ids, by provider and then value.
    ids: Vec<ProviderId>,
    /// Its poster, once fetched.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) poster: Option<PictureInfo>,
    /// Its backdrop, once fetched: in rows that show one (Home's first).
    #[serde(skip_serializing_if = "Option::is_none")]
    backdrop: Option<PictureInfo>,
    /// Its title logo (catalog.md#artwork), once chosen and fetched: in
    /// rows that show a backdrop, where the title sits over art.
    #[serde(skip_serializing_if = "Option::is_none")]
    logo: Option<PictureInfo>,
    /// Its logo's tone, once read: over dark art, a client shows the title
    /// as text in place of a `dark` logo.
    #[serde(skip_serializing_if = "Option::is_none")]
    logo_tone: Option<LogoTone>,
    /// Whether the profile has watched it: for a show, every one of its
    /// own episodes aired and here (specials apart).
    watched: bool,
    /// A show's own episodes aired and here that the profile hasn't
    /// watched (specials apart): its badge.
    #[serde(skip_serializing_if = "Option::is_none")]
    left: Option<i64>,
    /// Of a show's own episodes aired and here, those the profile has
    /// watched: once one is, the badge counts those `left`.
    #[serde(skip_serializing_if = "Option::is_none")]
    watched_episodes: Option<i64>,
    /// Where the profile may resume it, if anywhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    resume: Option<ResumeInfo>,
    /// An episode's place in its show, for a card that names it ("S5 E4 ·
    /// Missiles"). Its `poster`, `backdrop` and `logo` are its show's.
    #[serde(skip_serializing_if = "Option::is_none")]
    episode: Option<EpisodeCard>,
    /// Whether it's in the profile's My List.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    in_my_list: bool,
    /// On shows, whether the signed-in profile follows this show.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) following: Option<bool>,
    /// Whether My List can hold it: a work at the top of its tree, not an
    /// extra (catalog.md#peoples-data).
    listable: bool,
    /// The profile's own rating, 1 to 10 (shown as five stars, halves
    /// allowed), if it has rated it.
    #[serde(skip_serializing_if = "Option::is_none")]
    rating: Option<i64>,
}

/// An episode, as a card names it (web.md#a-works-page, Continue Watching).
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct EpisodeCard {
    /// Its show: the card opens it.
    show: Uuid,
    /// Its show's title, which the card names first.
    show_title: String,
    /// Its season's number: 0 for specials ("Special 3", never "S0 E3").
    #[serde(skip_serializing_if = "Option::is_none")]
    season: Option<i64>,
    /// Its number in its season.
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<i64>,
    /// The last episode its file holds, for two episodes in one file
    /// ("S1 E1–2").
    #[serde(skip_serializing_if = "Option::is_none")]
    last_number: Option<i64>,
    /// The show's next episode, not begun: the card says "Next episode"
    /// rather than the time left.
    next: bool,
    /// How long it runs: its copy's duration, else the provider's
    /// runtime.
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    /// Its still, once fetched or found beside its file.
    #[serde(skip_serializing_if = "Option::is_none")]
    still: Option<PictureInfo>,
}

/// Where a profile may resume a work.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct ResumeInfo {
    position_ms: i64,
    /// The copy's duration, as played, when it's known.
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
}

impl From<catalog::Resume> for ResumeInfo {
    fn from(resume: catalog::Resume) -> Self {
        Self { position_ms: resume.position, duration_ms: resume.duration }
    }
}

/// `works` as lists show them to `profile`, in the same order, with their
/// backdrops where `backdrops`. A work merged away meanwhile is left out:
/// the work it went into is read next time. A show's `watched` and `left`
/// count its episodes `access` sees; an episode names its show.
pub(crate) async fn cards(
    state: &AppState,
    profile: Uuid,
    access: &catalog::Access,
    works: Vec<catalog::WorkSummary>,
    backdrops: bool,
) -> Result<Vec<WorkInfo>, CatalogError> {
    cards_with(state, profile, access, works, backdrops, &HashSet::new()).await
}

/// [`cards`], with those of `next` named as their show's next episode, not
/// begun (Continue Watching's).
pub(crate) async fn cards_with(
    state: &AppState,
    profile: Uuid,
    access: &catalog::Access,
    works: Vec<catalog::WorkSummary>,
    backdrops: bool,
    next: &HashSet<Uuid>,
) -> Result<Vec<WorkInfo>, CatalogError> {
    let catalog = &state.catalog;
    let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
    let unavailable: Vec<_> = works.iter().filter(|w| w.reachable == 0 && w.copies > 0).map(|w| w.id).collect();
    let reasons = catalog.unavailable_copies(access, &unavailable).await?;
    let mut facts = catalog.work_facts(&ids).await?;
    let mut data = catalog.people_data(profile, &ids).await?;
    let listable = catalog.listable(&ids).await?;
    let shows: Vec<Uuid> = works.iter().filter(|w| w.kind == "show").map(|w| w.id).collect();
    let followed = catalog.followed_shows(profile, &shows).await?;
    let (seasons, counts) = if shows.is_empty() {
        (HashMap::new(), HashMap::new())
    } else {
        (catalog.season_counts(&shows).await?, catalog.show_counts(access, profile, &shows).await?)
    };
    let episodes: Vec<Uuid> = works.iter().filter(|w| w.kind == "episode").map(|w| w.id).collect();
    let (mut places, with, mut stills, durations) = if episodes.is_empty() {
        (HashMap::new(), HashMap::new(), HashMap::new(), HashMap::new())
    } else {
        (
            catalog.episode_places(access, &episodes).await?,
            catalog.played_with(&episodes).await?,
            catalog.chosen_pictures(&episodes, "thumb").await?,
            catalog.durations(access, &episodes).await?,
        )
    };
    // The pair's other numbers, for "E1–2".
    let others: Vec<Uuid> = with.values().flatten().copied().collect();
    let other_places = if others.is_empty() { HashMap::new() } else { catalog.episode_places(access, &others).await? };
    let runtimes = if episodes.is_empty() { HashMap::new() } else { catalog.runtimes(&episodes).await? };
    // An episode's pictures are its show's.
    let pictured: Vec<Uuid> = works
        .iter()
        .map(|w| if w.kind == "episode" { places.get(&w.id).map_or(w.id, |p| p.show) } else { w.id })
        .collect();
    let [posters, backdrop, logos] = if backdrops {
        catalog.chosen_pictures_of(&pictured, ["poster", "backdrop", "logo"]).await?
    } else {
        let [posters] = catalog.chosen_pictures_of(&pictured, ["poster"]).await?;
        [posters, HashMap::new(), HashMap::new()]
    };
    Ok(works
        .into_iter()
        .zip(pictured)
        .filter_map(|(w, pictured)| {
            let facts = facts.remove(&w.id)?;
            let data = data.remove(&w.id).unwrap_or_default();
            let seasons = (w.kind == "show").then(|| seasons.get(&w.id).copied().unwrap_or(0));
            let (watched, left, watched_episodes) = match counts.get(&w.id) {
                Some(c) if w.kind == "show" => (
                    c.episodes > 0 && c.episodes_watched >= c.episodes,
                    Some(c.episodes - c.episodes_watched),
                    Some(c.episodes_watched),
                ),
                _ if w.kind == "show" => (false, Some(0), Some(0)),
                _ => (data.watched, None, None),
            };
            let episode = places.remove(&w.id).map(|place| {
                let last_number = with
                    .get(&w.id)
                    .into_iter()
                    .flatten()
                    .filter_map(|o| other_places.get(o))
                    .filter(|o| o.season == place.season)
                    .filter_map(|o| o.number)
                    .max()
                    .filter(|n| place.number.is_some_and(|own| *n > own));
                EpisodeCard {
                    show: place.show,
                    show_title: place.show_title,
                    season: place.season,
                    number: place.number,
                    last_number,
                    next: next.contains(&w.id),
                    duration_ms: durations.get(&w.id).copied().or_else(|| runtimes.get(&w.id).copied()),
                    still: stills.remove(&w.id).map(|p| PictureInfo::new(w.id, p)),
                }
            });
            Some(WorkInfo {
                following: (w.kind == "show").then(|| followed.contains(&w.id)),
                id: w.id,
                kind: w.kind,
                title: w.title,
                year: w.year,
                copies: w.copies,
                seasons,
                available: w.reachable > 0,
                unavailable: match reasons.get(&w.id) {
                    // Neither: its discs skip a number.
                    None | Some((0, 0)) => None,
                    Some((0, _)) => Some(CardUnavailable::Offline),
                    Some((_, 0)) => Some(CardUnavailable::Missing),
                    Some(_) => Some(CardUnavailable::Mixed),
                },
                origin: facts.origin,
                original_title: facts.original_title,
                summary: facts.summary,
                ids: facts.ids.into_iter().map(|(provider, value)| ProviderId { provider, value }).collect(),
                poster: posters.get(&pictured).cloned().map(|p| PictureInfo::new(pictured, p)),
                backdrop: backdrop.get(&pictured).cloned().map(|p| PictureInfo::new(pictured, p)),
                logo_tone: logos.get(&pictured).and_then(|p| LogoTone::named(p.tone.as_deref())),
                logo: logos.get(&pictured).cloned().map(|p| PictureInfo::new(pictured, p)),
                watched,
                left,
                watched_episodes,
                // A next episode not begun has no place to resume.
                resume: data.resume.map(ResumeInfo::from).filter(|_| !next.contains(&w.id)),
                episode,
                in_my_list: data.listed.is_some(),
                listable: listable.contains(&w.id),
                rating: data.rating,
            })
        })
        .collect())
}

/// An id a provider knows a work by.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct ProviderId {
    /// `tmdb`, `imdb`…
    pub(crate) provider: String,
    pub(crate) value: String,
}

/// A library's works in the requested order. Until one is matched online, it's titled as
/// its files' names say.
#[utoipa::path(
    get,
    path = "/libraries/{id}/works",
    operation_id = "list_library_works",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id"), WorksQuery),
    responses(
        (status = 200, description = "A page of its works", body = WorkList),
        (status = 400, description = "`limit`, `after` or a filter can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn works(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<WorksQuery>, QueryRejection>,
) -> Response {
    listing(state, headers, id, query, false).await
}

#[derive(Serialize, ToSchema)]
pub(crate) struct LibraryStop {
    /// Pass to the listing as from.
    value: String,
    count: usize,
}

/// Letter or year counts in the order of the filtered library.
#[utoipa::path(
    get,
    path = "/libraries/{id}/letters",
    operation_id = "list_library_letters",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id"), WorksQuery),
    responses(
        (status = 200, description = "Stops in listing order", body = [LibraryStop]),
        (status = 400, description = "Invalid sort, filter or page", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn letters(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<WorksQuery>, QueryRejection>,
) -> Response {
    listing(state, headers, id, query, true).await
}

async fn listing(
    state: AppState,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<WorksQuery>, QueryRejection>,
    letters: bool,
) -> Response {
    use catalog::{LibraryOrder, LibraryPlace, WorksAfter};
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let bad = || ApiError::new(ErrorCode::BadRequest, "libraries.badPage").into_response();
    let Ok(Query(query)) = query else {
        return bad();
    };
    let limit = take!(paging::limit(query.limit));
    let Some(order) = LibraryOrder::named(
        query.sort.as_deref().unwrap_or("title"),
        query.descending.unwrap_or(false),
        viewer.profile,
    ) else {
        return bad();
    };
    let key = |(id, (key, sort_title))| WorksAfter { id, key, sort_title };
    let after = take!(paging::after(query.after.as_deref())).map(key);
    let before = take!(paging::after(query.before.as_deref())).map(key);
    let place = match (after, before, query.from.as_deref()) {
        (None, None, None) => LibraryPlace::Start,
        _ if letters => return bad(),
        (Some(key), None, None) => LibraryPlace::After(key),
        (None, Some(key), None) => LibraryPlace::Before(key),
        (None, None, Some(from)) => match order.from(from) {
            Some(place) => place,
            None => return bad(),
        },
        _ => return bad(),
    };
    let effective = take!(crate::profile_limits::effective_in(&state, &viewer, id).await);
    match state.catalog.library(id).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    let watch = match query.watch.as_deref().map(catalog::WatchStatus::named) {
        Some(Some(status)) => Some((viewer.profile, status)),
        Some(None) => return bad(),
        None => None,
    };
    let filter = catalog::WorksFilter {
        available: query.available.unwrap_or(false),
        watch,
        genre: query.genre.filter(|g| !g.is_empty()),
    };
    let cpu = state.jobs.cpu();
    let access = &effective.access;
    if letters {
        return match state.catalog.library_letters(cpu, access, id, &filter, order).await {
            Ok(stops) => Json(stops.into_iter().map(|(value, count)| LibraryStop { value, count }).collect::<Vec<_>>())
                .into_response(),
            Err(err) => internal(&err),
        };
    }
    let page = match state.catalog.library_window(cpu, access, id, &filter, order, (place, limit)).await {
        Ok(page) => page,
        Err(err) => return internal(&err),
    };
    let write = |r: &WorksAfter| paging::write_keys(r.id, &(&r.key, &r.sort_title));
    let previous = page.rows.first().filter(|_| page.start > 0).map(write);
    let next = page.rows.last().filter(|_| page.start + page.rows.len() < page.total).map(write);
    let ids: Vec<Uuid> = page.rows.iter().map(|r| r.id).collect();
    let items = match crate::collections::in_order(&state, viewer.profile, access, &ids).await {
        Ok(items) => items,
        Err(err) => return internal(&err),
    };
    Json(WorkList { items, previous, next, start: page.start, total: page.total as i64 }).into_response()
}

/// The genres among a library's works, for its Filters.
#[derive(Serialize, ToSchema)]
pub(crate) struct GenreList {
    /// By name, each with how many of the works the profile sees have it.
    items: Vec<GenreInfo>,
}

/// A genre among a library's works.
#[derive(Serialize, ToSchema)]
pub(crate) struct GenreInfo {
    /// As the provider names it: what `genre` filters works by.
    name: String,
    works: i64,
}

/// The genres of a library's works that the profile sees, for Filters.
#[utoipa::path(
    get,
    path = "/libraries/{id}/genres",
    operation_id = "list_library_genres",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 200, description = "Its genres", body = GenreList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn genres(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else {
        return ApiError::not_found().into_response();
    };
    let effective = take!(crate::profile_limits::effective_in(&state, &viewer, id).await);
    match state.catalog.library(id).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    match state.catalog.library_genres(&effective.access, id).await {
        Ok(genres) => {
            Json(GenreList { items: genres.into_iter().map(|g| GenreInfo { name: g.genre, works: g.works }).collect() })
                .into_response()
        }
        Err(err) => internal(&err),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct FoldersQuery {
    /// The folder to list, by its whole path; the top (`/`, or the drives
    /// on Windows) if not sent.
    path: Option<String>,
}

/// A folder's folders on the server's computer.
#[derive(Serialize, ToSchema)]
pub(crate) struct FolderList {
    /// The folder listed; none for the top.
    path: Option<String>,
    /// The folder above, where there is one.
    parent: Option<String>,
    items: Vec<FolderInfo>,
    /// More folders were there than are listed.
    more: bool,
}

#[derive(Serialize, ToSchema)]
pub(crate) struct FolderInfo {
    name: String,
    /// Its whole path, to list it or to use as a location's root.
    path: String,
}

/// The folders on the server's computer, for choosing a location's root.
/// Hidden folders and a NAS's or disk's own are left out.
#[utoipa::path(
    get,
    path = "/folders",
    operation_id = "list_folders",
    tag = "libraries",
    params(FoldersQuery),
    responses(
        (status = 200, description = "The folders", body = FolderList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "That folder isn't there, or can't be read", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn folders(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<FoldersQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = admin(&state, &headers).await {
        return *response;
    }
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "libraries.badPath").into_response();
    };
    let path = query.path.map(PathBuf::from);
    match sources_local::browse(path.as_deref()).await {
        Ok(listed) => {
            let text = |path: PathBuf| path.to_string_lossy().into_owned();
            Json(FolderList {
                path: listed.path.map(text),
                parent: listed.parent.map(text),
                items: listed
                    .folders
                    .into_iter()
                    .map(|folder| FolderInfo { name: folder.name, path: text(folder.path) })
                    .collect(),
                more: listed.more,
            })
            .into_response()
        }
        Err(_) => ApiError::new(ErrorCode::NotFound, "libraries.folderMissing").into_response(),
    }
}

/// An administrator, with administration confirmed
/// (accounts.md#confirming-for-administration): for Settings' routes.
pub(crate) async fn admin(state: &AppState, headers: &HeaderMap) -> Result<Viewer, Box<Response>> {
    let viewer = manager(state, headers).await?;
    if !state.auth.confirmed(headers).await {
        return Err(Box::new(
            ApiError::new(ErrorCode::ConfirmationRequired, "auth.confirmationRequired").into_response(),
        ));
    }
    Ok(viewer)
}

/// As [`admin`], for a read a page asks again by itself while it's open:
/// administration has to be confirmed, but the read doesn't count as using
/// it. The 4 hours would never end under an open page otherwise.
pub(crate) async fn admin_watching(state: &AppState, headers: &HeaderMap) -> Result<Viewer, Box<Response>> {
    let viewer = manager(state, headers).await?;
    confirmation_held(state, headers).await?;
    Ok(viewer)
}

/// Refuses a request whose administration isn't confirmed now, without
/// counting it as using it.
pub(crate) async fn confirmation_held(state: &AppState, headers: &HeaderMap) -> Result<(), Box<Response>> {
    match state.auth.confirmation_held(headers).await {
        Ok(true) => Ok(()),
        Ok(false) => {
            Err(Box::new(ApiError::new(ErrorCode::ConfirmationRequired, "auth.confirmationRequired").into_response()))
        }
        Err(()) => Err(Box::new(ApiError::new(ErrorCode::Internal, "errors.internal").into_response())),
    }
}

/// Whether a scan is checking `location` now.
pub(crate) fn scanning(state: &AppState, location: Uuid) -> bool {
    state.scans.get().is_some_and(|(scanner, _)| scanner.progress().iter().any(|p| p.location == location))
}

/// An administrator's profile, for what an administrator does outside
/// Settings (a work's metadata, Needs a match, problems), which never asks
/// the password again.
pub(crate) async fn manager(state: &AppState, headers: &HeaderMap) -> Result<Viewer, Box<Response>> {
    match state.auth.viewer(headers).await {
        None => Err(Box::new(ApiError::unauthorized().into_response())),
        Some(viewer) if !viewer.admin => {
            Err(Box::new(ApiError::new(ErrorCode::Forbidden, "errors.adminsOnly").into_response()))
        }
        Some(viewer) => Ok(viewer),
    }
}

pub(crate) fn invalid(field: &'static str, why: impl Into<Text>) -> Response {
    ApiError::invalid(field, why).into_response()
}

/// A catalog refusal as its answer (`ApiError::from_catalog`), or the
/// server's own failure.
fn internal(err: &CatalogError) -> Response {
    if let Some(refused) = ApiError::from_catalog(err) {
        return refused.into_response();
    }
    internal_error!("libraries.unreadable", "the libraries can't be read or written: {err}")
}

/// Queues seek previews' look through every location, as a library turns
/// them on.
async fn queue_previews(state: &AppState) {
    if state.previews.get().is_none() {
        return;
    }
    let every = playback::previews::EVERY_LOCATION;
    if let Err(err) = state.jobs.queue(playback::previews::PREVIEWS, every, jobs::Class::Upkeep, false).await {
        tracing::error!("seek previews can't be queued: {err}");
    }
}

/// Tells clients a library was added, changed or removed.
pub(crate) fn publish(state: &AppState, library: Uuid) {
    state.hub.publish(Event::library_changed(library));
}

/// The libraries whose pages may show what `library` loses, asked before
/// its files go: a title in two of them is unavailable in both once its
/// last copy that plays goes.
async fn sharing(state: &AppState, library: Uuid) -> Vec<Uuid> {
    state.catalog.libraries_sharing(library).await.unwrap_or_else(|err| {
        tracing::warn!(%library, "the libraries sharing its titles can't be read: {err}");
        vec![library]
    })
}

/// Tells clients that files left `libraries` for good (forgotten, or their
/// folder or library removed): each library's files changed, and, once for
/// all that may show their works (`shown`), so did those, which may have
/// lost a copy or gone.
pub(crate) fn publish_files_left(state: &AppState, libraries: &[Uuid], shown: &[Uuid]) {
    for library in libraries {
        state.hub.publish(Event::library_files_changed(*library));
    }
    if let Some(event) = Event::works_changed(shown, false) {
        state.hub.publish(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(to_read: u64, read: u64, reading_since: Option<i64>) -> scan::ScanProgress {
        scan::ScanProgress {
            library: Uuid::from_u128(1),
            location: Uuid::from_u128(2),
            started: 1_000,
            first: false,
            listed: true,
            found: 1000,
            to_read,
            read,
            grouped: 1000 - to_read + read,
            reading_since,
        }
    }

    #[test]
    fn the_time_left_is_told_once_the_pace_is_known() {
        let counts = catalog::LibraryCounts::default();
        assert_eq!(status_of(&[], 0, counts).seconds_left, None, "nothing runs");
        // 100 of 400 read in 20 seconds: 60 seconds for the 300 left.
        let one = progress(400, 100, Some(10_000));
        let status = status_of(&[one], 30_000, counts);
        assert!(status.scanning && status.listed);
        assert_eq!(status.seconds_left, Some(60));
        assert_eq!(status.started.as_deref(), Some("1970-01-01T00:00:01Z"));
        assert_eq!(status_of(&[one], 15_000, counts).seconds_left, None, "too soon to tell");
        assert_eq!(status_of(&[progress(400, 0, None)], 30_000, counts).seconds_left, None);
        assert_eq!(status_of(&[progress(400, 400, Some(10_000))], 30_000, counts).seconds_left, Some(0));
        // Two scans: both must be told, and they run side by side.
        let both = status_of(&[one, progress(400, 0, None)], 30_000, counts);
        assert_eq!((both.seconds_left, both.found, both.read), (None, 2000, 100));
        let quicker = progress(400, 300, Some(10_000));
        assert_eq!(status_of(&[one, quicker], 30_000, counts).seconds_left, Some(60));
        let unlisted = scan::ScanProgress { listed: false, ..progress(0, 0, None) };
        assert_eq!(status_of(&[unlisted], 30_000, counts).seconds_left, None, "still listing");
    }

    #[test]
    fn a_profile_whose_limits_hide_works_is_told_only_of_the_files_it_sees() {
        let counts = catalog::LibraryCounts { files: 120, identified: 100, fetched: 90 };
        let status = seen_only(status_of(&[progress(400, 100, Some(10_000))], 30_000, counts));
        assert!(status.scanning && status.listed);
        assert_eq!((status.found, status.to_read, status.read, status.grouped), (120, 0, 0, 120));
        assert_eq!(status.seconds_left, None);
        assert_eq!((status.files, status.identified, status.fetched), (120, 100, 90));
    }

    #[test]
    fn a_library_fills_while_one_of_its_scans_is_a_first() {
        let counts = catalog::LibraryCounts::default();
        assert!(!status_of(&[], 0, counts).first);
        let later = progress(0, 0, None);
        assert!(!status_of(&[later], 0, counts).first);
        let first = scan::ScanProgress { first: true, ..later };
        assert!(status_of(&[later, first], 0, counts).first);
    }
}
