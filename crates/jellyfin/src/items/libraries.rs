//! The profile's libraries as Jellyfin's views, wherever apps list or open
//! them, each with its cover (jellyfin.md#libraries-covers).

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use catalog::{Access, Cover, Library};
use uuid::Uuid;

use super::images::aspect;
use super::{Item, NameId, QueryResult, check_user};
use crate::client::Q;
use crate::ids::hex;
use crate::lists::{cover_tag, narrowed};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// A library kind's Jellyfin `CollectionType`: movies and shows so far.
/// Music and videos come with phase 1c.
fn collection_type(kind: &str) -> Option<&'static str> {
    match kind {
        "movies" => Some("movies"),
        "shows" => Some("tvshows"),
        _ => None,
    }
}

/// The views: the movie and show libraries the profile sees, as
/// Jellyfin's `CollectionFolder`s.
pub(crate) async fn libraries(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Library>> {
    let seen = jellyfin.inner.catalog.libraries_seen(&caller.limits.access).await?;
    Ok(seen.into_iter().filter(|l| collection_type(&l.kind).is_some()).collect())
}

/// [`libraries`], in the profile's order: its own, else the shared one.
pub(crate) async fn libraries_in_order(
    jellyfin: &Jellyfin,
    profile: Uuid,
    access: &catalog::Access,
) -> JfResult<Vec<catalog::ProfileLibrary>> {
    let listed = jellyfin.inner.catalog.profile_libraries(profile).await?.into_iter();
    Ok(listed.filter(|l| access.sees_library(l.library.id) && collection_type(&l.library.kind).is_some()).collect())
}

/// [`libraries`], sorted by name.
async fn libraries_by_name(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Library>> {
    let mut libraries = libraries(jellyfin, caller).await?;
    libraries.sort_by_cached_key(|library| library.name.to_lowercase());
    Ok(libraries)
}

/// `libraries` as views, in order, each with its cover as its `Primary`
/// picture; the trouble reading those leaves the libraries listed.
pub(super) async fn as_views(jellyfin: &Jellyfin, libraries: &[&Library]) -> Vec<Item> {
    let covers = match covers(jellyfin, libraries).await {
        Ok(covers) => covers,
        Err(_) => {
            tracing::warn!("the libraries are listed without their covers");
            HashMap::new()
        }
    };
    libraries.iter().map(|library| view(jellyfin, library, covers.get(&library.id))).collect()
}

pub(super) fn view(jellyfin: &Jellyfin, library: &Library, cover: Option<&Cover>) -> Item {
    let shape = cover.map(|cover| metadata::cover::shape(cover, "poster"));
    Item {
        name: library.name.clone(),
        server_id: jellyfin.server_id(),
        id: hex(library.id),
        etag: Some(hex(library.id)),
        sort_name: Some(library.name.to_lowercase()),
        is_folder: true,
        kind: "CollectionFolder",
        collection_type: collection_type(&library.kind),
        media_type: "Unknown",
        location_type: Some("FileSystem"),
        play_access: Some("Full"),
        image_tags: Some(cover.map(|cover| ("Primary", cover_tag(jellyfin, library.id, cover))).into_iter().collect()),
        primary_image_aspect_ratio: aspect(shape.as_ref()),
        ..Item::with_images()
    }
}

/// The covers of `libraries`, by library: none for one with nothing to show.
///
/// Apps load pictures without a token, and an address can be passed on, so a
/// cover is the same whoever asks: of titles that every profile that sees the
/// library sees, never one that some of them are kept from. An old address
/// opens the cover as it is now.
async fn covers(jellyfin: &Jellyfin, libraries: &[&Library]) -> JfResult<HashMap<Uuid, Cover>> {
    let mut accesses: Vec<Access> = Vec::new();
    for profile in jellyfin.inner.accounts.every_profile().await? {
        let access = jellyfin.effective(profile, false).await?.access;
        if !accesses.contains(&access) {
            accesses.push(access);
        }
    }
    let mut covers = HashMap::new();
    for library in libraries {
        let shown = accesses.iter().filter(|access| access.sees_library(library.id));
        // Shown to nobody, it has none.
        let Some(all) = shown.fold(None, |all, access| Some(narrowed(all, access))) else { continue };
        if let Some(cover) = jellyfin.inner.catalog.library_cover(&all, library.id).await? {
            covers.insert(library.id, Cover::Composed(cover));
        }
    }
    Ok(covers)
}

/// The cover of the library `id`, with whether it was asked for by the tag
/// it has now: `None` when `id` isn't a library's, `Err` when it has none, or
/// `caller` doesn't see it.
pub(super) async fn cover(
    jellyfin: &Jellyfin,
    caller: Option<&Caller>,
    id: Uuid,
    q: &Q,
) -> JfResult<Option<(Cover, bool)>> {
    let libraries = jellyfin.inner.catalog.libraries().await?;
    let Some(library) = libraries.iter().find(|library| library.id == id) else { return Ok(None) };
    if collection_type(&library.kind).is_none() || caller.is_some_and(|caller| !caller.limits.access.sees_library(id)) {
        return Err(JfError::NotFound);
    }
    let cover = covers(jellyfin, &[library]).await?.remove(&id).ok_or(JfError::NotFound)?;
    let tagged = q.get("tag").is_some_and(|asked| asked == cover_tag(jellyfin, id, &cover));
    Ok(Some((cover, tagged)))
}

/// `/UserViews`: the profile's libraries, in its order, then the views.
pub(super) async fn views(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let mut items = root(&jellyfin, &caller).await?;
    // Live TV's trouble (said by `has_live`) leaves the libraries listed.
    if crate::live_tv::has_live(&jellyfin, &caller).await.unwrap_or(false) {
        items.push(live_view(&jellyfin).await);
    }
    Ok(Json(QueryResult::all(items)))
}

/// Libraries in the profile's order followed by its nonempty list views.
/// Live TV appears separately in UserViews.
pub(super) async fn root(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Item>> {
    let libraries = libraries_in_order(jellyfin, caller.token.profile, &caller.limits.access).await?;
    let libraries: Vec<&Library> = libraries.iter().map(|l| &l.library).collect();
    let mut items = as_views(jellyfin, &libraries).await;
    items.extend(crate::lists::views(jellyfin, caller, &libraries).await?);
    Ok(items)
}

/// Live TV's view, where apps open it from (jellyfin.md#live-tv).
pub(super) async fn live_view(jellyfin: &Jellyfin) -> Item {
    let id = hex(crate::live_tv::view_id(jellyfin));
    let name = i18n::Text::new("jellyfin.liveTv").render(jellyfin.language(None).await);
    Item {
        sort_name: Some(name.to_lowercase()),
        name,
        server_id: jellyfin.server_id(),
        etag: Some(id.clone()),
        id,
        is_folder: true,
        kind: "UserView",
        collection_type: Some("livetv"),
        media_type: "Unknown",
        location_type: Some("Virtual"),
        play_access: Some("Full"),
        ..Item::with_images()
    }
}

pub(super) async fn user_views(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    check_user(&caller, &user)?;
    views(State(jellyfin), caller, q).await
}

/// The libraries Infuse checks when opening its home screen.
pub(super) async fn grouping_options(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    user: Option<Path<String>>,
    q: Q,
) -> JfResult<Json<Vec<NameId>>> {
    if let Some(Path(user)) = user {
        check_user(&caller, &user)?;
    }
    if let Some(user) = q.get("UserId") {
        check_user(&caller, user)?;
    }
    let libraries = libraries_by_name(&jellyfin, &caller).await?;
    Ok(Json(libraries.into_iter().map(|library| NameId { name: library.name, id: hex(library.id) }).collect()))
}

/// `/Library/MediaFolders`: the libraries, sorted by name, which tools that
/// offer a choice of them ask for (LatestArr). Jellyfin lists every library
/// there to its administrators; a token here is one profile's, so it lists
/// the libraries that profile may open, as `/UserViews` does, and no folders
/// on disk. Jellyfin leaves hidden folders out before `isHidden` filters,
/// so `isHidden=true` finds none there, and none here.
pub(super) async fn media_folders(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    if q.flag("isHidden") == Some(true) {
        return Ok(Json(QueryResult::all(Vec::new())));
    }
    let mut items = root(&jellyfin, &caller).await?;
    items.sort_by_cached_key(|item| item.name().to_lowercase());
    Ok(Json(QueryResult::all(items)))
}

/// Infuse probes this administrator endpoint when opening a library.
pub(super) async fn virtual_folders(_caller: Caller) -> JfError {
    JfError::Forbidden
}
