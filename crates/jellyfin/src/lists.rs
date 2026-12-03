//! Collections and playlists as Jellyfin's apps read and change them
//! (jellyfin.md#collections-and-playlists): a library's collections are
//! `BoxSet`s under a Collections view, the profile's playlists are
//! `Playlist`s under a Playlists view, each listed and opened by `/Items`
//! with its id as `ParentId`, and changed by Jellyfin's own routes:
//!
//! - `POST /Collections?name&ids&parentId`, `POST` and `DELETE
//!   /Collections/{id}/Items?ids`: an administrator's profile's token
//!   only. A collection made here remembers the token that made it, named
//!   as its app is, and is shown as kept by it.
//! - `POST /Playlists` (query or body), `GET` and `POST /Playlists/{id}`,
//!   `GET`, `POST` and `DELETE /Playlists/{id}/Items`, `POST
//!   /Playlists/{id}/Items/{entry}/Move/{index}`, and `/Playlists/{id}/Users`
//!   answering that only its profile has it.
//!
//! Built-in collections (Recently Added and the rest) stay off the
//! Collections view: apps have their own rows for those.
//!
//! TMDB's film series aren't collections: they're box sets
//! (jellyfin.md#box-sets), `BoxSet`s too but under a Box sets view of their
//! own, read-only, each listing the films the profile may see in release
//! order, never those the server doesn't have.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use catalog::{
    Access, BOX_SET_LISTED_FROM, BoxSetCover, BoxSetPart, BoxSetView, CatalogError, Collection, NewCollection, Playlist,
};
use serde::Serialize;
use uuid::Uuid;

use crate::client::{Body, Q};
use crate::ids::{hex, parse};
use crate::items::{Fields, Folder, Item, QueryResult, build, check_user, named, page_limit};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// The most works a box set or a playlist lists through here.
const CONTENTS_AT_MOST: u32 = 5000;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/collections", post(create_collection))
        .route("/collections/{id}/items", post(add_to_collection).delete(remove_from_collection))
        .route("/playlists", post(create_playlist))
        .route("/playlists/{id}", get(get_playlist).post(update_playlist))
        .route("/playlists/{id}/items", get(playlist_items).post(add_to_playlist).delete(remove_from_playlist))
        .route("/playlists/{id}/items/{entry}/move/{index}", post(move_in_playlist))
        .route("/playlists/{id}/users", get(playlist_users))
        .route("/playlists/{id}/users/{user}", get(playlist_user).post(share).delete(unshare))
}

/// The box sets the caller sees, in `library` or every library it sees:
/// the collections there, built-in ones apart, with something in them for
/// it (or a rule about the person looking), by title.
async fn box_sets(
    jellyfin: &Jellyfin,
    caller: &Caller,
    library: Option<Uuid>,
) -> JfResult<Vec<(Collection, i64, Option<Uuid>)>> {
    let catalog = &jellyfin.inner.catalog;
    let mut found = Vec::new();
    for seen in crate::items::libraries(jellyfin, caller).await? {
        if library.is_some_and(|l| l != seen.id) {
            continue;
        }
        for collection in catalog.library_collections(seen.id).await? {
            if let Some(shown) = shown(jellyfin, caller, collection).await? {
                found.push(shown);
            }
        }
    }
    found.sort_by(|a, b| {
        catalog::sort_title(&a.0.title).cmp(&catalog::sort_title(&b.0.title)).then(a.0.id.cmp(&b.0.id))
    });
    Ok(found)
}

/// `collection` with how many works it has for the caller and its first,
/// if it's a box set the caller sees: not a built-in one, and with
/// something in it for it (or emptied only by its conditions about the
/// person looking, not by its limits).
async fn shown(
    jellyfin: &Jellyfin,
    caller: &Caller,
    collection: Collection,
) -> JfResult<Option<(Collection, i64, Option<Uuid>)>> {
    if collection.builtin.is_some() {
        return Ok(None);
    }
    let access = &caller.limits.access;
    let (first, count) =
        jellyfin.inner.catalog.collection_works(access, caller.token.profile, &collection, None, 0, 1).await?;
    let catalog = &jellyfin.inner.catalog;
    if count == 0 && !catalog.listed_when_empty(access, caller.token.profile, &collection).await? {
        return Ok(None);
    }
    Ok(Some((collection, count, first.first().copied())))
}

/// The box set `id`, if the caller sees it: in a library it sees, as
/// [`shown`] says, or any but a built-in one for an administrator.
async fn box_set(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<(Collection, i64, Option<Uuid>)>> {
    let catalog = &jellyfin.inner.catalog;
    let Some(collection) = catalog.collection(id).await? else { return Ok(None) };
    let seen = crate::items::libraries(jellyfin, caller).await?.iter().any(|l| l.id == collection.library);
    if !seen || collection.builtin.is_some() {
        return Ok(None);
    }
    // An administrator opens an empty one too, as just made by `POST /Collections`.
    if caller.token.role.is_admin() {
        let access = &caller.limits.access;
        let (first, count) =
            jellyfin.inner.catalog.collection_works(access, caller.token.profile, &collection, None, 0, 1).await?;
        return Ok(Some((collection, count, first.first().copied())));
    }
    shown(jellyfin, caller, collection).await
}

async fn poster(jellyfin: &Jellyfin, work: Option<Uuid>) -> JfResult<Option<catalog::Picture>> {
    match work {
        Some(work) => Ok(jellyfin.inner.catalog.chosen_picture(work, "poster").await?),
        None => Ok(None),
    }
}

async fn box_set_item(jellyfin: &Jellyfin, collection: &Collection, count: i64, first: Option<Uuid>) -> JfResult<Item> {
    let poster = poster(jellyfin, first).await?;
    Ok(Folder {
        id: collection.id,
        name: collection.title.clone(),
        kind: "BoxSet",
        collection_type: None,
        media_type: "Unknown",
        overview: collection.summary.clone(),
        parent: Some(jellyfin.inner.keys.collections_view()),
        children: Some(count),
        poster: poster.as_ref(),
        created: Some(collection.created),
    }
    .item(jellyfin))
}

/// The box sets (TMDB's film series) the caller sees in the Box sets view:
/// with two films it may see, hidden ones never, by name.
async fn tmdb_box_sets(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<BoxSetView>> {
    Ok(jellyfin.inner.catalog.box_sets_seen(&caller.limits.access, false, BOX_SET_LISTED_FROM).await?)
}

/// The box set `id` as the caller sees it, if it sees a film of it.
async fn tmdb_box_set(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<BoxSetView>> {
    Ok(jellyfin.inner.catalog.box_set(&caller.limits.access, id, false).await?)
}

fn tmdb_box_set_item(jellyfin: &Jellyfin, view: &BoxSetView, backdrop: Option<&catalog::Picture>) -> Item {
    let poster = match &view.cover {
        Some(BoxSetCover::Own(picture) | BoxSetCover::Film(_, picture)) => Some(picture),
        None => None,
    };
    let mut item = Folder {
        id: view.set.id,
        name: view.set.name.clone(),
        kind: "BoxSet",
        collection_type: None,
        media_type: "Unknown",
        overview: view.set.summary.clone(),
        parent: Some(jellyfin.inner.keys.box_sets_view()),
        children: Some(i64::try_from(view.have).unwrap_or(i64::MAX)),
        poster,
        created: Some(view.set.created),
    }
    .item(jellyfin);
    item.backdrop_image_tags = backdrop.map(|p| crate::items::tag(&p.hash)).into_iter().collect();
    item
}

async fn tmdb_box_set_items(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Item>> {
    let mut items = Vec::new();
    for view in tmdb_box_sets(jellyfin, caller).await? {
        let backdrop = jellyfin.inner.catalog.box_set_picture(view.set.id, "backdrop").await?;
        items.push(tmdb_box_set_item(jellyfin, &view, backdrop.as_ref()));
    }
    Ok(items)
}

/// A box set's picture of `kind` (`poster` or `backdrop`), when `id` is a
/// box set: its cover as the caller sees it (its own, else its first film
/// it may see), or with no token, as everyone sees it. `Err` when it's a
/// box set the caller doesn't see, or one without such a picture.
pub(crate) async fn box_set_picture(
    jellyfin: &Jellyfin,
    caller: Option<&Caller>,
    id: Uuid,
    kind: &str,
) -> JfResult<Option<catalog::Picture>> {
    let catalog = &jellyfin.inner.catalog;
    if catalog.box_set_entry(id).await?.is_none() {
        return Ok(None);
    }
    let access = caller.map_or_else(Access::everything, |c| c.limits.access.clone());
    let view = catalog.box_set(&access, id, false).await?.ok_or(JfError::NotFound)?;
    let picture = match kind {
        "poster" => view.cover.map(|cover| match cover {
            BoxSetCover::Own(picture) | BoxSetCover::Film(_, picture) => picture,
        }),
        "backdrop" => catalog.box_set_picture(id, "backdrop").await?,
        _ => None,
    };
    picture.map(Some).ok_or(JfError::NotFound)
}

/// Whether `id` is a box set (TMDB's): changed only in the web client.
async fn is_tmdb_box_set(jellyfin: &Jellyfin, id: Uuid) -> JfResult<bool> {
    Ok(id == jellyfin.inner.keys.box_sets_view() || jellyfin.inner.catalog.box_set_entry(id).await?.is_some())
}

async fn playlist_item(jellyfin: &Jellyfin, caller: &Caller, playlist: &Playlist) -> JfResult<Item> {
    let entries = jellyfin.inner.catalog.playlist_entries(&caller.limits.access, playlist).await?;
    let poster = poster(jellyfin, entries.first().map(|e| e.work)).await?;
    Ok(Folder {
        id: playlist.id,
        name: playlist.title.clone(),
        kind: "Playlist",
        collection_type: None,
        media_type: "Video",
        overview: None,
        parent: Some(jellyfin.inner.keys.playlists_view()),
        children: Some(i64::try_from(entries.len()).unwrap_or(i64::MAX)),
        poster: poster.as_ref(),
        created: Some(playlist.created),
    }
    .item(jellyfin))
}

fn view(jellyfin: &Jellyfin, id: Uuid, name_key: &'static str, language: &str, playlists: bool) -> Item {
    Folder {
        id,
        name: i18n::Text::new(name_key).render(language),
        kind: if playlists { "ManualPlaylistsFolder" } else { "CollectionFolder" },
        collection_type: Some(if playlists { "playlists" } else { "boxsets" }),
        media_type: "Unknown",
        overview: None,
        parent: None,
        children: None,
        poster: None,
        created: None,
    }
    .item(jellyfin)
}

async fn collections_view(jellyfin: &Jellyfin) -> Item {
    let language = jellyfin.language(None).await;
    view(jellyfin, jellyfin.inner.keys.collections_view(), "jellyfin.collections", language, false)
}

async fn box_sets_view(jellyfin: &Jellyfin) -> Item {
    let language = jellyfin.language(None).await;
    view(jellyfin, jellyfin.inner.keys.box_sets_view(), "boxSets.view", language, false)
}

async fn playlists_view(jellyfin: &Jellyfin) -> Item {
    let language = jellyfin.language(None).await;
    view(jellyfin, jellyfin.inner.keys.playlists_view(), "jellyfin.playlists", language, true)
}

/// The Collections, Box sets and Playlists views, each where it has
/// something.
pub(crate) async fn views(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Item>> {
    let mut views = Vec::new();
    if !box_sets(jellyfin, caller, None).await?.is_empty() {
        views.push(collections_view(jellyfin).await);
    }
    if !tmdb_box_sets(jellyfin, caller).await?.is_empty() {
        views.push(box_sets_view(jellyfin).await);
    }
    if !jellyfin.inner.catalog.playlists(caller.token.profile).await?.is_empty() {
        views.push(playlists_view(jellyfin).await);
    }
    Ok(views)
}

/// A view, a box set or a playlist named by `/Items/{id}`.
pub(crate) async fn item(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<Item>> {
    if id == jellyfin.inner.keys.collections_view() {
        return Ok(Some(collections_view(jellyfin).await));
    }
    if id == jellyfin.inner.keys.playlists_view() {
        return Ok(Some(playlists_view(jellyfin).await));
    }
    if id == jellyfin.inner.keys.box_sets_view() {
        return Ok(Some(box_sets_view(jellyfin).await));
    }
    if let Some(view) = tmdb_box_set(jellyfin, caller, id).await? {
        let backdrop = jellyfin.inner.catalog.box_set_picture(id, "backdrop").await?;
        return Ok(Some(tmdb_box_set_item(jellyfin, &view, backdrop.as_ref())));
    }
    if let Some((collection, count, first)) = box_set(jellyfin, caller, id).await? {
        return Ok(Some(box_set_item(jellyfin, &collection, count, first).await?));
    }
    if let Some(playlist) = jellyfin.inner.catalog.playlist(caller.token.profile, id).await? {
        return Ok(Some(playlist_item(jellyfin, caller, &playlist).await?));
    }
    Ok(None)
}

/// The work whose poster is a box set's or a playlist's cover, when `id`
/// is one: seen as the caller sees it, or with no token, as everyone's
/// box set or its profile's playlist.
pub(crate) async fn cover(jellyfin: &Jellyfin, caller: Option<&Caller>, id: Uuid) -> JfResult<Option<Uuid>> {
    let catalog = &jellyfin.inner.catalog;
    if let Some(collection) = catalog.collection(id).await? {
        let (access, profile) = match caller {
            Some(caller) => {
                if !caller.limits.access.sees_library(collection.library) {
                    return Err(JfError::NotFound);
                }
                (caller.limits.access.clone(), caller.token.profile)
            }
            None => (Access::everything(), Uuid::nil()),
        };
        let (first, _) = catalog.collection_works(&access, profile, &collection, None, 0, 1).await?;
        return first.first().copied().map(Some).ok_or(JfError::NotFound);
    }
    let Some(owner) = catalog.playlist_owner(id).await? else { return Ok(None) };
    if caller.is_some_and(|c| c.token.profile != owner) {
        return Err(JfError::NotFound);
    }
    let access = caller.map_or_else(Access::everything, |c| c.limits.access.clone());
    let Some(playlist) = catalog.playlist(owner, id).await? else { return Err(JfError::NotFound) };
    let entries = catalog.playlist_entries(&access, &playlist).await?;
    entries.first().map(|e| Some(e.work)).ok_or(JfError::NotFound)
}

/// `/Items` for the Collections or Playlists view, a box set or a playlist
/// (`ParentId`), or for `IncludeItemTypes` of `BoxSet` and `Playlist`
/// alone: `None` for anything else.
pub(crate) async fn items(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> JfResult<Option<Response>> {
    let asked: Vec<String> = q.list("IncludeItemTypes").iter().map(|t| t.to_ascii_lowercase()).collect();
    let parent = q.get("ParentId").and_then(parse);
    let only_lists = !asked.is_empty() && asked.iter().all(|t| t == "boxset" || t == "playlist");
    // A library's Collections tab asks with the library as `ParentId`.
    let library = match parent {
        Some(parent) if only_lists && q.list("Ids").is_empty() => {
            crate::items::libraries(jellyfin, caller).await?.iter().find(|l| l.id == parent).map(|l| l.id)
        }
        _ => None,
    };
    if q.list("Ids").is_empty() && (parent.is_none() || library.is_some()) && only_lists {
        let mut items = Vec::new();
        if asked.iter().any(|t| t == "boxset") {
            items.extend(box_set_items(jellyfin, caller, library).await?);
            // Collections first, then box sets; a library's Collections tab
            // has collections only.
            if library.is_none() {
                items.extend(tmdb_box_set_items(jellyfin, caller).await?);
            }
        }
        if library.is_none() && asked.iter().any(|t| t == "playlist") {
            items.extend(playlist_items_of(jellyfin, caller).await?);
        }
        if let Some(term) = q.get("SearchTerm").map(str::to_lowercase) {
            items.retain(|i| i.name().to_lowercase().contains(&term));
        }
        return Ok(Some(paged(items, q).into_response()));
    }
    let Some(parent) = parent else { return Ok(None) };
    if parent == jellyfin.inner.keys.collections_view() {
        return Ok(Some(paged(box_set_items(jellyfin, caller, None).await?, q).into_response()));
    }
    if parent == jellyfin.inner.keys.playlists_view() {
        return Ok(Some(paged(playlist_items_of(jellyfin, caller).await?, q).into_response()));
    }
    if parent == jellyfin.inner.keys.box_sets_view() {
        return Ok(Some(paged(tmdb_box_set_items(jellyfin, caller).await?, q).into_response()));
    }
    if let Some(view) = tmdb_box_set(jellyfin, caller, parent).await? {
        // The films it may see, in release order: never one the server
        // doesn't have.
        let entries: Vec<(Uuid, Option<Uuid>)> = view
            .parts
            .iter()
            .filter_map(|p| if let BoxSetPart::Here(w) = p { Some((*w, None)) } else { None })
            .take(usize::try_from(CONTENTS_AT_MOST).unwrap_or(usize::MAX))
            .collect();
        return Ok(Some(contents(jellyfin, caller, q, &entries).await?.into_response()));
    }
    if let Some((collection, ..)) = box_set(jellyfin, caller, parent).await? {
        let (works, _) = jellyfin
            .inner
            .catalog
            .collection_works(&caller.limits.access, caller.token.profile, &collection, None, 0, CONTENTS_AT_MOST)
            .await?;
        let entries: Vec<(Uuid, Option<Uuid>)> = works.into_iter().map(|w| (w, None)).collect();
        return Ok(Some(contents(jellyfin, caller, q, &entries).await?.into_response()));
    }
    if let Some(playlist) = jellyfin.inner.catalog.playlist(caller.token.profile, parent).await? {
        return Ok(Some(playlist_contents(jellyfin, caller, q, &playlist).await?.into_response()));
    }
    Ok(None)
}

async fn box_set_items(jellyfin: &Jellyfin, caller: &Caller, library: Option<Uuid>) -> JfResult<Vec<Item>> {
    let mut items = Vec::new();
    for (collection, count, first) in box_sets(jellyfin, caller, library).await? {
        items.push(box_set_item(jellyfin, &collection, count, first).await?);
    }
    Ok(items)
}

async fn playlist_items_of(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Item>> {
    let mut items = Vec::new();
    for playlist in jellyfin.inner.catalog.playlists(caller.token.profile).await? {
        items.push(playlist_item(jellyfin, caller, &playlist).await?);
    }
    Ok(items)
}

fn paged(items: Vec<Item>, q: &Q) -> Json<QueryResult<Item>> {
    let total = items.len();
    let start = usize::try_from(q.number("StartIndex").unwrap_or(0)).unwrap_or(0).min(total);
    Json(QueryResult::new(items.into_iter().skip(start).take(page_limit(q)).collect(), total, start))
}

/// Works in order, a page of them, each with its playlist entry's id
/// where it has one.
async fn contents(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    entries: &[(Uuid, Option<Uuid>)],
) -> JfResult<Json<QueryResult<Item>>> {
    let total = entries.len();
    let start = usize::try_from(q.number("StartIndex").unwrap_or(0)).unwrap_or(0).min(total);
    let page: Vec<(Uuid, Option<Uuid>)> = entries.iter().skip(start).take(page_limit(q)).copied().collect();
    let ids: Vec<Uuid> = page.iter().map(|(w, _)| *w).collect();
    let built = build(jellyfin, caller, named(jellyfin, caller, &ids).await?, Fields::of(q)).await?;
    let items = page
        .into_iter()
        .filter_map(|(work, entry)| {
            let item = built.iter().find(|i| parse(i.hex_id()) == Some(work))?.clone();
            Some(match entry {
                Some(entry) => item.in_playlist(entry),
                None => item,
            })
        })
        .collect();
    Ok(Json(QueryResult::new(items, total, start)))
}

async fn playlist_contents(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    playlist: &Playlist,
) -> JfResult<Json<QueryResult<Item>>> {
    let entries = jellyfin.inner.catalog.playlist_entries(&caller.limits.access, playlist).await?;
    let entries: Vec<(Uuid, Option<Uuid>)> = entries.into_iter().map(|e| (e.work, Some(e.id))).collect();
    contents(jellyfin, caller, q, &entries).await
}

/// Jellyfin's answer to a create: the new item's id.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Created {
    id: String,
}

/// A catalog refusal as Jellyfin answers it.
fn refused(err: CatalogError) -> JfError {
    match err {
        CatalogError::Invalid { why, .. } => JfError::BadRequest(why),
        CatalogError::Rule(problem) => JfError::BadRequestWhy(problem.why),
        err => err.into(),
    }
}

fn ids_of(q: &Q, name: &str) -> Vec<Uuid> {
    q.list(name).iter().filter_map(|id| parse(id)).collect()
}

/// Collections change only by an administrator's profile.
fn manager(caller: &Caller) -> JfResult<()> {
    if caller.token.role.is_admin() { Ok(()) } else { Err(JfError::Forbidden) }
}

/// What made a collection: the token, named as its app is.
fn kept_by(caller: &Caller) -> (Uuid, String) {
    (caller.token.id, caller.token.app.clone())
}

/// `POST /Collections?name&ids&parentId`: a collection chosen by hand, in
/// the library `parentId` names or its first work's.
async fn create_collection(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<Created>> {
    manager(&caller)?;
    // Box sets are TMDB's: none is made here.
    if q.get("parentId").and_then(parse).is_some_and(|p| p == jellyfin.inner.keys.box_sets_view()) {
        return Err(JfError::Forbidden);
    }
    let catalog = &jellyfin.inner.catalog;
    let works = ids_of(&q, "ids");
    let libraries = crate::items::libraries(&jellyfin, &caller).await?;
    let library = match q.get("parentId").and_then(parse).filter(|p| libraries.iter().any(|l| l.id == *p)) {
        Some(library) => library,
        None => {
            let first = works.first().ok_or(JfError::BadRequest("jellyfin.collectionLibrary"))?;
            catalog
                .libraries_of(&caller.limits.access, *first)
                .await?
                .into_iter()
                .find(|l| libraries.iter().any(|seen| seen.id == l.id))
                .ok_or(JfError::BadRequest("jellyfin.collectionLibrary"))?
                .id
        }
    };
    let new = NewCollection {
        library,
        title: q.get("name").unwrap_or_default().to_owned(),
        summary: None,
        rule: None,
        works,
        builtin: None,
        kept_by: Some(kept_by(&caller)),
    };
    let made = catalog.add_collection(new).await.map_err(refused)?;
    jellyfin.library_changed(library);
    Ok(Json(Created { id: hex(made.id) }))
}

async fn changed_collection(jellyfin: &Jellyfin, caller: &Caller, id: &str) -> JfResult<Collection> {
    manager(caller)?;
    let id = parse(id).ok_or(JfError::NotFound)?;
    // A box set is changed only in the web client.
    if is_tmdb_box_set(jellyfin, id).await? {
        return Err(JfError::Forbidden);
    }
    // An administrator changes one emptied by its changes too.
    let found = jellyfin.inner.catalog.collection(id).await?.filter(|c| c.builtin.is_none());
    let found = found.filter(|c| caller.limits.access.sees_library(c.library));
    found.ok_or(JfError::NotFound)
}

/// `POST /Collections/{id}/Items?ids`: adds works to a collection chosen
/// by hand, at its end.
async fn add_to_collection(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<StatusCode> {
    let collection = changed_collection(&jellyfin, &caller, &id).await?;
    let kept = collection.kept_by.map(|_| kept_by(&caller));
    jellyfin.inner.catalog.add_to_collection(collection.id, &ids_of(&q, "ids"), kept).await.map_err(refused)?;
    jellyfin.library_changed(collection.library);
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /Collections/{id}/Items?ids`: takes works out of a collection
/// chosen by hand.
async fn remove_from_collection(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<StatusCode> {
    let collection = changed_collection(&jellyfin, &caller, &id).await?;
    let kept = collection.kept_by.map(|_| kept_by(&caller));
    jellyfin.inner.catalog.remove_from_collection(collection.id, &ids_of(&q, "ids"), kept).await.map_err(refused)?;
    jellyfin.library_changed(collection.library);
    Ok(StatusCode::NO_CONTENT)
}

/// The works a request names, from its query or else its body.
fn listed_ids(q: &Q, body: &Body) -> Vec<Uuid> {
    let from_query = ids_of(q, "ids");
    if !from_query.is_empty() {
        return from_query;
    }
    match body.get("Ids") {
        Some(serde_json::Value::Array(ids)) => ids.iter().filter_map(|v| v.as_str().and_then(parse)).collect(),
        _ => Vec::new(),
    }
}

/// `POST /Playlists`: a playlist of the caller's profile, named and filled
/// from the query (`name`, `ids`, `userId`) or else the body
/// (`CreatePlaylistDto`).
async fn create_playlist(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    q: Q,
    body: Body,
) -> JfResult<Json<Created>> {
    if let Some(user) = q.get("userId").or_else(|| body.str("UserId")) {
        check_user(&caller, user)?;
    }
    if shares(&body) {
        return Err(JfError::BadRequest("jellyfin.playlistsOwn"));
    }
    let name = q.get("name").or_else(|| body.str("Name")).unwrap_or_default().to_owned();
    let works = listed_ids(&q, &body);
    let made = jellyfin
        .inner
        .catalog
        .add_playlist(&caller.limits.access, caller.token.profile, &name, None, &works)
        .await
        .map_err(refused)?;
    Ok(Json(Created { id: hex(made.id) }))
}

async fn own(jellyfin: &Jellyfin, caller: &Caller, id: &str) -> JfResult<Playlist> {
    let id = parse(id).ok_or(JfError::NotFound)?;
    jellyfin.inner.catalog.playlist(caller.token.profile, id).await?.ok_or(JfError::NotFound)
}

/// Jellyfin's `PlaylistDto`.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct PlaylistAnswer {
    open_access: bool,
    shares: Vec<serde_json::Value>,
    item_ids: Vec<String>,
}

/// `GET /Playlists/{id}`: its works' ids; never shared.
async fn get_playlist(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
) -> JfResult<Json<PlaylistAnswer>> {
    let playlist = own(&jellyfin, &caller, &id).await?;
    let entries = jellyfin.inner.catalog.playlist_entries(&caller.limits.access, &playlist).await?;
    Ok(Json(PlaylistAnswer {
        open_access: false,
        shares: Vec::new(),
        item_ids: entries.iter().map(|e| hex(e.work)).collect(),
    }))
}

/// `POST /Playlists/{id}` (`UpdatePlaylistDto`): its name, and with `Ids`
/// its works, all of them in that order. Sharing it answers `400`: a
/// playlist is its profile's alone.
async fn update_playlist(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    body: Body,
) -> JfResult<StatusCode> {
    let playlist = own(&jellyfin, &caller, &id).await?;
    if shares(&body) {
        return Err(JfError::BadRequest("jellyfin.playlistsOwn"));
    }
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    if let Some(serde_json::Value::Array(ids)) = body.get("Ids") {
        let works: Vec<Uuid> = ids.iter().filter_map(|v| v.as_str().and_then(parse)).collect();
        if playlist.rule.is_some() {
            return Err(JfError::BadRequest("catalog.playlists.smart"));
        }
        let entries = catalog.playlist_entries(access, &playlist).await?;
        let old: Vec<Uuid> = entries.iter().map(|e| e.id).collect();
        catalog
            .replace_playlist_entries(access, caller.token.profile, playlist.id, &old, &works)
            .await
            .map_err(refused)?;
    }
    if let Some(name) = body.str("Name") {
        catalog.change_playlist(access, caller.token.profile, playlist.id, Some(name), None).await.map_err(refused)?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /Playlists/{id}/Items`: its entries, in order, each with its
/// `PlaylistItemId`.
async fn playlist_items(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let playlist = own(&jellyfin, &caller, &id).await?;
    playlist_contents(&jellyfin, &caller, &q, &playlist).await
}

/// `POST /Playlists/{id}/Items?ids&position`: adds works, at the end or
/// at `position`.
async fn add_to_playlist(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<StatusCode> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let playlist = own(&jellyfin, &caller, &id).await?;
    let at = q.number("position").and_then(|p| usize::try_from(p).ok());
    jellyfin
        .inner
        .catalog
        .add_to_playlist(&caller.limits.access, caller.token.profile, playlist.id, &ids_of(&q, "ids"), at)
        .await
        .map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /Playlists/{id}/Items?entryIds`: takes entries out.
async fn remove_from_playlist(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<StatusCode> {
    let playlist = own(&jellyfin, &caller, &id).await?;
    let entries = ids_of(&q, "entryIds");
    jellyfin.inner.catalog.remove_from_playlist(caller.token.profile, playlist.id, &entries).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /Playlists/{id}/Items/{entry}/Move/{index}`.
async fn move_in_playlist(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((id, entry, index)): Path<(String, String, String)>,
) -> JfResult<StatusCode> {
    let playlist = own(&jellyfin, &caller, &id).await?;
    let entry = parse(&entry).ok_or(JfError::NotFound)?;
    let index: usize = index.parse().map_err(|_| JfError::NotFound)?;
    jellyfin
        .inner
        .catalog
        .move_in_playlist(caller.token.profile, playlist.id, entry, catalog::MoveTo::Index(index))
        .await
        .map_err(refused)?
        .ok_or(JfError::NotFound)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /Playlists/{id}/Users`: nobody else has it.
async fn playlist_users(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
) -> JfResult<Json<Vec<serde_json::Value>>> {
    own(&jellyfin, &caller, &id).await?;
    Ok(Json(Vec::new()))
}

/// `GET /Playlists/{id}/Users/{user}`: only its own profile, which may
/// change it.
async fn playlist_user(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((id, user)): Path<(String, String)>,
) -> JfResult<Json<serde_json::Value>> {
    own(&jellyfin, &caller, &id).await?;
    check_user(&caller, &user)?;
    Ok(Json(serde_json::json!({ "UserId": user, "CanEdit": true })))
}

/// Sharing a playlist with another user: playlists are their profile's
/// alone, so it's refused with `400`.
async fn share(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((id, _user)): Path<(String, String)>,
) -> JfResult<StatusCode> {
    own(&jellyfin, &caller, &id).await?;
    Err(JfError::BadRequest("jellyfin.playlistsOwn"))
}

/// Taking another user off a playlist: nobody else is on it.
async fn unshare(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((id, _user)): Path<(String, String)>,
) -> JfResult<StatusCode> {
    own(&jellyfin, &caller, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether a create or an update asks to share the playlist, which is
/// refused: a playlist is its profile's alone.
fn shares(body: &Body) -> bool {
    body.flag("IsPublic") == Some(true)
        || matches!(body.get("Users"), Some(serde_json::Value::Array(users)) if !users.is_empty())
}
