//! The profile's playlists (catalog.md#collections-and-playlists,
//! web.md#libraries): every profile makes, orders and deletes its own,
//! smart ones too, and nobody sees another profile's. A whole show in one
//! is one entry that plays on from the profile's next episode. Up next can
//! be saved as one.

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{Access, CatalogError, Playlist, PlaylistPlace, SmartRule};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::artwork::PictureInfo;
use crate::collections::{ListPlace, MoveRequest, failed, in_order, rule_order};
use crate::error::{ApiError, ErrorCode};
use crate::language::Lang;
use crate::libraries::WorkInfo;
use crate::paging;
use crate::profile_limits::viewer_and_access;
use crate::works::internal;
use crate::{AppState, Viewer};

/// A playlist, as its profile sees it.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlaylistInfo {
    id: Uuid,
    title: String,
    /// Whether a rule finds its works (it "updates itself").
    smart: bool,
    /// A smart one's rule, as it's kept (catalog.md#smart-rules).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    rule: Option<serde_json::Value>,
    /// Whether it's a smart one whose rule this version of the server can't
    /// read (a newer one wrote it): it has no `rule` and holds nothing until
    /// it's given a new rule, or a server that can read it.
    rule_unreadable: bool,
    /// How many entries it has that the profile may see.
    count: usize,
    /// How long those run, whole, a show's episodes left out; none when
    /// nothing says.
    #[serde(skip_serializing_if = "Option::is_none")]
    runtime_minutes: Option<i64>,
    /// Its first posters, for its cover: four make a 2×2, else the first.
    covers: Vec<PictureInfo>,
    /// When it was made and last changed, in milliseconds.
    created: i64,
    updated: i64,
}

/// The profile's playlists.
#[derive(Serialize, ToSchema)]
pub(crate) struct PlaylistList {
    /// By name.
    items: Vec<PlaylistInfo>,
}

/// An entry of a playlist.
#[derive(Serialize, ToSchema)]
pub(crate) struct EntryInfo {
    /// What Move and Remove name: a work can be in a playlist twice. A
    /// smart one's entries are its works.
    id: Uuid,
    /// A show plays on from the profile's next episode.
    work: WorkInfo,
}

/// A playlist's entries, in order.
#[derive(Serialize, ToSchema)]
pub(crate) struct EntryList {
    items: Vec<EntryInfo>,
}

/// A page of a playlist's entries.
#[derive(Serialize, ToSchema)]
pub(crate) struct EntryPage {
    /// In order.
    items: Vec<EntryInfo>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every entry the profile may see.
    total: i64,
}

/// A page of a playlist's entries.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct EntriesQuery {
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// A page's `next`: the page after it.
    after: Option<String>,
}

/// One playlist by itself, with how long it runs.
async fn whole(state: &AppState, access: &Access, playlist: Playlist) -> Result<PlaylistInfo, CatalogError> {
    let entries = state.catalog.playlist_entries(access, &playlist).await?;
    let works: Vec<_> = entries.into_iter().map(|entry| entry.work).collect();
    let minutes = state.catalog.run_time(access, looks_in(&playlist), &works).await?;
    let firsts = catalog::first_works(works.iter().copied());
    let covers =
        in_order(state, playlist.profile, access, &firsts).await?.into_iter().filter_map(|c| c.poster).collect();
    Ok(info(playlist, works.len(), minutes, covers))
}

/// The libraries a smart one's rule looks in; `None` for everywhere.
fn looks_in(playlist: &Playlist) -> Option<Vec<Uuid>> {
    playlist.rule.as_ref().and_then(|rule| catalog::RuleScope::Everywhere.libraries(rule))
}

/// Only the posters are needed here. As on a work card, an episode
/// uses its show's picture when the profile can see that show.
async fn posters(
    state: &AppState,
    access: &Access,
    works: &[Uuid],
) -> Result<HashMap<Uuid, PictureInfo>, CatalogError> {
    let seen = state.catalog.sees_all(access, works).await?;
    if seen.is_empty() {
        return Ok(HashMap::new());
    }
    let works: Vec<_> = seen.into_iter().collect();
    let places = state.catalog.episode_places(access, &works).await?;
    let pictured = |id: &Uuid| places.get(id).map_or(*id, |place| place.show);
    let pictures = state.catalog.chosen_pictures(&works.iter().map(pictured).collect::<Vec<_>>(), "poster").await?;
    Ok(works
        .into_iter()
        .filter_map(|id| {
            let work = pictured(&id);
            Some((id, PictureInfo::new(work, pictures.get(&work)?.clone())))
        })
        .collect())
}

fn info(playlist: Playlist, count: usize, runtime_minutes: Option<i64>, covers: Vec<PictureInfo>) -> PlaylistInfo {
    let smart = playlist.smart();
    PlaylistInfo {
        id: playlist.id,
        title: playlist.title,
        smart,
        rule: playlist.rule.as_ref().map(SmartRule::to_json),
        rule_unreadable: playlist.unreadable,
        count,
        runtime_minutes,
        covers,
        created: playlist.created,
        updated: playlist.updated,
    }
}

/// The signed-in profile's playlists, by name.
#[utoipa::path(
    get,
    path = "/playlists",
    operation_id = "list_playlists",
    tag = "playlists",
    responses(
        (status = 200, description = "Its playlists", body = PlaylistList),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let (viewer, access) = take!(viewer_and_access(&state, &headers).await);
    let answer = async {
        let lists = state.catalog.playlists_with_works(&access, viewer.profile).await?;
        let mut holds = Vec::with_capacity(lists.len());
        let mut firsts = HashSet::new();
        // A poster is shared across all lists. A running time is shared
        // only by lists that look in the same libraries.
        let mut asked: HashMap<Option<Vec<Uuid>>, HashSet<Uuid>> = HashMap::new();
        for (playlist, works) in lists {
            let libraries = looks_in(&playlist);
            asked.entry(libraries.clone()).or_default().extend(&works);
            let cover = catalog::first_works(works.iter().copied());
            firsts.extend(cover.iter().copied());
            holds.push((playlist, libraries, works, cover));
        }
        let pictures = posters(&state, &access, &firsts.into_iter().collect::<Vec<_>>()).await?;
        let mut run_times = HashMap::new();
        for (libraries, works) in asked {
            let works: Vec<Uuid> = works.into_iter().collect();
            run_times.insert(libraries.clone(), state.catalog.run_times(&access, libraries, &works).await?);
        }
        let items = holds
            .into_iter()
            .map(|(playlist, libraries, works, cover)| {
                let minutes = run_times.get(&libraries).and_then(|times| times.minutes(&works));
                let covers = cover.iter().filter_map(|id| pictures.get(id).cloned()).collect();
                info(playlist, works.len(), minutes, covers)
            })
            .collect();
        Ok::<_, CatalogError>(PlaylistList { items })
    };
    match answer.await {
        Ok(list) => Json(list).into_response(),
        Err(err) => internal(&err),
    }
}

/// A new playlist.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewPlaylistRequest {
    /// 1 to 200 characters, not another of the profile's.
    title: String,
    /// A smart one's rule (catalog.md#smart-rules): labels only for
    /// administrators and an account's main profile.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    rule: Option<serde_json::Value>,
    /// Its works, in order, for one that isn't smart: at most 1,000.
    #[serde(default)]
    works: Vec<Uuid>,
}

/// Reads and checks `rule` as `viewer` saves it for a playlist. Nothing for
/// the one it has (`kept`), which stays, whatever it names that's gone.
async fn checked_rule(
    state: &AppState,
    viewer: &Viewer,
    access: &Access,
    rule: &serde_json::Value,
    kept: Option<&SmartRule>,
) -> Result<Option<SmartRule>, Box<Response>> {
    let rule = SmartRule::parse(rule).map_err(|problem| Box::new(ApiError::rule(&problem).into_response()))?;
    if kept == Some(&rule) {
        return Ok(None);
    }
    let labels = crate::profile_limits::sees_labels(state, viewer).await?;
    let checked = state.catalog.check_rule(access, &rule, catalog::RuleScope::Everywhere, labels).await;
    checked.map_err(|err| Box::new(failed(&err)))?;
    Ok(Some(rule))
}

/// Makes a playlist for the signed-in profile: works in the order given,
/// each one it may see, or a rule.
#[utoipa::path(
    post,
    path = "/playlists",
    operation_id = "add_playlist",
    tag = "playlists",
    request_body = NewPlaylistRequest,
    responses(
        (status = 201, description = "Made", body = PlaylistInfo),
        (status = 400, description = "The body isn't a playlist", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 422, description = "A field or the rule can't be used; `details` says where", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<NewPlaylistRequest>, JsonRejection>,
) -> Response {
    let (viewer, access) = take!(viewer_and_access(&state, &headers).await);
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.playlists.notAChange").into_response();
    };
    let rule = match &request.rule {
        Some(rule) => match checked_rule(&state, &viewer, &access, rule, None).await {
            Ok(rule) => rule,
            Err(response) => return *response,
        },
        None => None,
    };
    let made = match state
        .catalog
        .add_playlist(&access, viewer.profile, &request.title, rule.as_ref(), &request.works)
        .await
    {
        Ok(made) => made,
        Err(err) => return failed(&err),
    };
    match whole(&state, &access, made).await {
        Ok(info) => (StatusCode::CREATED, Json(info)).into_response(),
        Err(err) => internal(&err),
    }
}

async fn own(state: &AppState, viewer: &Viewer, id: Uuid) -> Result<Playlist, Box<Response>> {
    match state.catalog.playlist(viewer.profile, id).await {
        Ok(Some(playlist)) => Ok(playlist),
        Ok(None) => Err(Box::new(ApiError::not_found().into_response())),
        Err(err) => Err(Box::new(internal(&err))),
    }
}

/// One of the signed-in profile's playlists.
#[utoipa::path(
    get,
    path = "/playlists/{id}",
    operation_id = "get_playlist",
    tag = "playlists",
    params(("id" = Uuid, Path, description = "The playlist's id")),
    responses(
        (status = 200, description = "The playlist", body = PlaylistInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such playlist of the profile's", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (viewer, access) = take!(viewer_and_access(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let playlist = take!(own(&state, &viewer, id).await);
    match whole(&state, &access, playlist).await {
        Ok(info) => Json(info).into_response(),
        Err(err) => internal(&err),
    }
}

/// What changes in a playlist; a field not sent stays.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaylistChangeRequest {
    title: Option<String>,
    /// A rule makes it smart; null makes a smart one a list of what its
    /// rule finds now.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Object>)]
    rule: Option<Option<serde_json::Value>>,
}

fn present<'de, D: serde::Deserializer<'de>>(field: D) -> Result<Option<Option<serde_json::Value>>, D::Error> {
    Option::<serde_json::Value>::deserialize(field).map(Some)
}

/// Renames a playlist, or makes it update itself, or makes a smart one a
/// list again.
#[utoipa::path(
    patch,
    path = "/playlists/{id}",
    operation_id = "change_playlist",
    tag = "playlists",
    params(("id" = Uuid, Path, description = "The playlist's id")),
    request_body = PlaylistChangeRequest,
    responses(
        (status = 200, description = "Changed", body = PlaylistInfo),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such playlist of the profile's", body = ApiError),
        (status = 422, description = "A field or the rule can't be used; `details` says where. `rule_unreadable` when its rule can't be read, so it can't be made a list", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<PlaylistChangeRequest>, JsonRejection>,
) -> Response {
    let (viewer, access) = take!(viewer_and_access(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.playlists.notAChange").into_response();
    };
    let before = match state.catalog.playlist(viewer.profile, id).await {
        Ok(Some(before)) => before,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    let rule = match &request.rule {
        Some(Some(rule)) => match checked_rule(&state, &viewer, &access, rule, before.rule.as_ref()).await {
            Ok(rule) => rule.map(Some),
            Err(response) => return *response,
        },
        Some(None) => Some(None),
        None => None,
    };
    let title = request.title.as_deref();
    let changed =
        state.catalog.change_playlist(&access, viewer.profile, id, title, rule.as_ref().map(Option::as_ref)).await;
    match changed {
        Ok(Some(playlist)) => match whole(&state, &access, playlist).await {
            Ok(info) => Json(info).into_response(),
            Err(err) => internal(&err),
        },
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// Deletes one of the signed-in profile's playlists; its works stay.
#[utoipa::path(
    delete,
    path = "/playlists/{id}",
    operation_id = "remove_playlist",
    tag = "playlists",
    params(("id" = Uuid, Path, description = "The playlist's id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such playlist of the profile's", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match state.catalog.remove_playlist(viewer.profile, id).await {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// A playlist's entries, in order, a page at a time: those the profile
/// may no longer see left out. A page's place holds as entries are added,
/// taken out or moved meanwhile: the next page starts after the entry
/// shown last, where it is now.
#[utoipa::path(
    get,
    path = "/playlists/{id}/entries",
    operation_id = "list_playlist_entries",
    tag = "playlists",
    params(("id" = Uuid, Path, description = "The playlist's id"), EntriesQuery),
    responses(
        (status = 200, description = "A page of its entries", body = EntryPage),
        (status = 400, description = "`limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such playlist of the profile's", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn entries(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<EntriesQuery>, QueryRejection>,
) -> Response {
    let (viewer, access) = take!(viewer_and_access(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Query(query)) = query else { return paging::bad_query() };
    let limit = take!(paging::limit(query.limit));
    let after = take!(paging::after::<ListPlace>(query.after.as_deref()));
    let playlist = take!(own(&state, &viewer, id).await);
    // A place in this kind of playlist: after an entry, or in its rule's order.
    let after = match after {
        None => None,
        Some((id, ListPlace::Entry(position))) if !playlist.smart() => Some(PlaylistPlace::Entry { position, id }),
        Some((id, place)) => match playlist.rule.as_ref().and_then(|rule| place.rule(id, &rule_order(rule))) {
            Some(place) => Some(PlaylistPlace::Rule(place)),
            None => return paging::bad_after(),
        },
    };
    let answer = async {
        let Some(page) = state.catalog.playlist_entries_after(&access, &playlist, after.as_ref(), limit).await? else {
            return Ok(None);
        };
        let items = entry_infos(&state, viewer.profile, &access, page.items).await?;
        let next = page.next.map(|place| match place {
            PlaylistPlace::Entry { position, id } => paging::write_keys(id, &ListPlace::Entry(position)),
            PlaylistPlace::Rule(place) => {
                let order = playlist.rule.as_ref().map(rule_order).unwrap_or_default();
                let (id, place) = ListPlace::of_rule(place, &order);
                paging::write_keys(id, &place)
            }
        });
        Ok::<_, CatalogError>(Some(EntryPage { items, next, total: page.total }))
    };
    match answer.await {
        Ok(Some(page)) => Json(page).into_response(),
        Ok(None) => paging::bad_after(),
        Err(err) => internal(&err),
    }
}

async fn entry_infos(
    state: &AppState,
    profile: Uuid,
    access: &Access,
    entries: Vec<catalog::PlaylistEntry>,
) -> Result<Vec<EntryInfo>, CatalogError> {
    let mut works: Vec<Uuid> = entries.iter().map(|e| e.work).collect();
    works.sort_unstable();
    works.dedup();
    let cards = in_order(state, profile, access, &works).await?;
    let by_id: std::collections::HashMap<Uuid, WorkInfo> = cards.into_iter().map(|c| (c.id, c)).collect();
    // A work in it twice is a card for each.
    let items = entries
        .into_iter()
        .filter_map(|entry| by_id.get(&entry.work).map(|work| EntryInfo { id: entry.id, work: work.clone() }))
        .collect();
    Ok(items)
}

/// Works to add to a playlist, and where.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct AddEntriesRequest {
    /// In order, at most 1,000: movies, shows, episodes, tracks or books,
    /// each one the profile may see. One already in it is added again.
    works: Vec<Uuid>,
    /// Their place, from 0; the end unless given.
    #[serde(default)]
    at: Option<usize>,
}

/// Adds works to one of the signed-in profile's playlists.
#[utoipa::path(
    post,
    path = "/playlists/{id}/entries",
    operation_id = "add_playlist_entries",
    tag = "playlists",
    params(("id" = Uuid, Path, description = "The playlist's id")),
    request_body = AddEntriesRequest,
    responses(
        (status = 200, description = "Added: the new entries", body = EntryList),
        (status = 400, description = "The body isn't works", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such playlist of the profile's", body = ApiError),
        (status = 422, description = "It's smart, it's full, or a work can't go in it", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add_entries(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<AddEntriesRequest>, JsonRejection>,
) -> Response {
    let (viewer, access) = take!(viewer_and_access(&state, &headers).await);
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.notWorks").into_response();
    };
    let added = match state.catalog.add_to_playlist(&access, viewer.profile, id, &request.works, request.at).await {
        Ok(Some(added)) => added,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return failed(&err),
    };
    match entry_infos(&state, viewer.profile, &access, added).await {
        Ok(items) => Json(EntryList { items }).into_response(),
        Err(err) => internal(&err),
    }
}

/// Takes an entry out of one of the signed-in profile's playlists.
#[utoipa::path(
    delete,
    path = "/playlists/{id}/entries/{entry}",
    operation_id = "remove_playlist_entry",
    tag = "playlists",
    params(("id" = Uuid, Path, description = "The playlist's id"), ("entry" = Uuid, Path, description = "The entry's id")),
    responses(
        (status = 204, description = "Taken out"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such playlist of the profile's, or entry in it", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path((id, entry))) = ids else { return ApiError::not_found().into_response() };
    match state.catalog.remove_from_playlist(viewer.profile, id, &[entry]).await {
        Ok(Some(0) | None) => ApiError::not_found().into_response(),
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// Moves an entry to a new place in one of the signed-in profile's
/// playlists.
#[utoipa::path(
    put,
    path = "/playlists/{id}/entries/{entry}/position",
    operation_id = "move_playlist_entry",
    tag = "playlists",
    params(("id" = Uuid, Path, description = "The playlist's id"), ("entry" = Uuid, Path, description = "The entry's id")),
    request_body = MoveRequest,
    responses(
        (status = 204, description = "Moved"),
        (status = 400, description = "The body isn't a place", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such playlist of the profile's, or entry in it", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn move_entry(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
    request: Result<Json<MoveRequest>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path((id, entry))) = ids else { return ApiError::not_found().into_response() };
    let Some(to) = request.ok().and_then(|Json(request)| request.to()) else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.playlists.notAChange").into_response();
    };
    match state.catalog.move_in_playlist(viewer.profile, id, entry, to).await {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// The signed-in profile's playlists that hold a work, for the picker's
/// ticks.
#[derive(Serialize, ToSchema)]
pub(crate) struct WorkPlaylists {
    playlists: Vec<Uuid>,
}

/// Which of the signed-in profile's playlists hold a work.
#[utoipa::path(
    get,
    path = "/works/{id}/playlists",
    operation_id = "list_work_playlists",
    tag = "playlists",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "The playlists that hold it", body = WorkPlaylists),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn of_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(work)) = id else { return ApiError::not_found().into_response() };
    if let Err(response) = crate::profile_limits::seen(&state, &viewer, work).await {
        return *response;
    }
    match state.catalog.playlists_with(viewer.profile, work).await {
        Ok(playlists) => Json(WorkPlaylists { playlists }).into_response(),
        Err(err) => internal(&err),
    }
}

/// Up next saved as a playlist.
#[derive(Deserialize, ToSchema, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SaveQueueRequest {
    /// Its name; "Up next, Friday" (today) unless given.
    #[serde(default)]
    title: Option<String>,
}

/// Saves a session's Up next as a playlist of its profile's, in its order,
/// and leaves the queue as it is.
#[utoipa::path(
    post,
    path = "/playback/{session}/queue/playlist",
    operation_id = "save_queue_as_playlist",
    tag = "playback",
    params(("session" = Uuid, Path, description = "The playback session")),
    request_body = SaveQueueRequest,
    responses(
        (status = 201, description = "Saved", body = PlaylistInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such session of the profile's", body = ApiError),
        (status = 422, description = "Up next is empty, or the name can't be used", body = ApiError),
        (status = 503, description = "`unavailable`: the profile's limits can't be read now; `details.why` is `limits_unreadable`", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn save_queue(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    session: Result<Path<Uuid>, PathRejection>,
    request: Option<Json<SaveQueueRequest>>,
) -> Response {
    let (viewer, access) = take!(viewer_and_access(&state, &headers).await);
    let Ok(Path(session)) = session else { return ApiError::not_found().into_response() };
    let Some(playback) = state.playback.get() else {
        return ApiError::new(ErrorCode::NotFound, "queue.notFound").into_response();
    };
    // Only the session's own profile's queue.
    if playback.queue_owner(session) != Some(viewer.profile) {
        return ApiError::new(ErrorCode::NotFound, "queue.notFound").into_response();
    }
    let works: Vec<Uuid> = match playback.queue_held(session).await {
        Ok(view) => view.next.iter().map(|e| e.work).collect(),
        Err(err) => return crate::queue::queue_error(err),
    };
    if works.is_empty() {
        return ApiError::invalid("works", "catalog.playlists.nothingQueued").into_response();
    }
    let asked = request.and_then(|Json(r)| r.title);
    let named = asked.is_some();
    let title = match asked {
        Some(title) => title,
        None => {
            let day = state.context.zone().date_at(state.context.now_ms()).weekday();
            let day = WEEKDAYS[usize::try_from(day.to_monday_zero_offset()).unwrap_or(0) % 7];
            let day = language.t(day);
            language.t_with("builtIn.upNext", &[("date", &day)])
        }
    };
    // A name of its own made again the same day is numbered: "Up next,
    // Friday 2".
    let mut made = None;
    for n in 1..=SAVED_NAMES_TRIED {
        let title = if n == 1 { title.clone() } else { format!("{title} {n}") };
        match state.catalog.add_playlist(&access, viewer.profile, &title, None, &works).await {
            Ok(playlist) => {
                made = Some(playlist);
                break;
            }
            Err(CatalogError::Invalid { why: "catalog.playlists.titleTaken", .. }) if !named => {}
            Err(err) => return failed(&err),
        }
    }
    let Some(made) = made else {
        return ApiError::invalid("title", "catalog.playlists.titleTaken").into_response();
    };
    match whole(&state, &access, made).await {
        Ok(info) => (StatusCode::CREATED, Json(info)).into_response(),
        Err(err) => internal(&err),
    }
}

/// How many numbered names Save as a playlist tries for its own name.
const SAVED_NAMES_TRIED: usize = 50;

/// The weekdays' names, as keys, from Monday.
const WEEKDAYS: [&str; 7] = [
    "dates.weekdays.monday",
    "dates.weekdays.tuesday",
    "dates.weekdays.wednesday",
    "dates.weekdays.thursday",
    "dates.weekdays.friday",
    "dates.weekdays.saturday",
    "dates.weekdays.sunday",
];
