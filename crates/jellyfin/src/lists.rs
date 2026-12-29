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
//! - `GET /Items/{id}/Collections`: those a title is in.
//!
//! Built-in collections (Recently Added and the rest) stay off the
//! Collections view: apps have their own rows for those.
//!
//! TMDB's film series aren't collections: they're box sets
//! (jellyfin.md#box-sets), `BoxSet`s too but under a Box sets view of their
//! own, read-only, each listing the films the profile may see in release
//! order, never those the server doesn't have.

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use catalog::{
    Access, ArtChoice, BOX_SET_LISTED_FROM, BoxSetPart, BoxSetView, CatalogError, Collection, CollectionLook,
    ComposedCover, Cover, Library, NewCollection, Playlist, WorksSort,
};
use serde::Serialize;
use uuid::Uuid;

use crate::browse::{self, Held};
use crate::client::{Body, Q};
use crate::erased::{erased, get, post};
use crate::ids::{hex, parse};
use crate::items::{
    Fields, Folder, Item, LIMIT_AT_MOST, LISTED_KINDS, QueryResult, asks_episodes, build, check_user, excluded,
    kinds_of_media, listed_kinds, name_bounds, named, of_folders, offset_and_limit, page_limit, search_term,
    start_index, wants_media,
};
use crate::{Caller, Jellyfin, JfError, JfResult};

/// The most works a box set or a playlist lists through here.
pub(crate) const CONTENTS_AT_MOST: u32 = 5000;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/collections", post(create_collection))
        .route("/collections/{id}/items", post(add_to_collection).delete(erased(remove_from_collection)))
        .route("/items/{id}/collections", get(holding))
        .route("/playlists", post(create_playlist))
        .route("/playlists/{id}", get(get_playlist).post(erased(update_playlist)))
        .route(
            "/playlists/{id}/items",
            get(playlist_items).post(erased(add_to_playlist)).delete(erased(remove_from_playlist)),
        )
        .route("/playlists/{id}/items/{entry}/move/{index}", post(move_in_playlist))
        .route("/playlists/{id}/users", get(playlist_users))
        .route("/playlists/{id}/users/{user}", get(playlist_user).post(erased(share)).delete(erased(unshare)))
}

/// The box sets the caller sees, in `library` or every library it sees:
/// the collections there that `q` finds by name, built-in ones apart, with
/// something in them for it (or a rule about the person looking; every one
/// for an administrator), by title, each as it sees it.
async fn box_sets(
    jellyfin: &Jellyfin,
    caller: &Caller,
    library: Option<Uuid>,
    q: &Q,
) -> JfResult<Vec<(Collection, CollectionLook)>> {
    let catalog = &jellyfin.inner.catalog;
    let term = search_term(q);
    let mut collections = Vec::new();
    for seen in crate::items::libraries(jellyfin, caller).await? {
        if library.is_some_and(|l| l != seen.id) {
            continue;
        }
        let mut here = catalog.library_collections(seen.id).await?;
        here.retain(|c| c.builtin.is_none() && names(&c.title, term.as_deref()));
        collections.extend(here);
    }
    let mut found = shown(jellyfin, caller, collections).await?;
    found.sort_by(|a, b| {
        catalog::sort_title(&a.0.title).cmp(&catalog::sort_title(&b.0.title)).then(a.0.id.cmp(&b.0.id))
    });
    Ok(found)
}

/// Whether a collection or a playlist called `name` is found by `term`
/// ([`search_term`]), as a title is: each is, without one.
fn names(name: &str, term: Option<&str>) -> bool {
    term.is_none_or(|term| catalog::found_by(name, term))
}

/// Those of `collections`, all in libraries the caller sees, that it's
/// shown, each as it sees it.
async fn shown(
    jellyfin: &Jellyfin,
    caller: &Caller,
    collections: Vec<Collection>,
) -> JfResult<Vec<(Collection, CollectionLook)>> {
    let (access, admin) = (&caller.limits.access, caller.token.role.is_admin());
    Ok(jellyfin.inner.catalog.collections_shown(access, caller.token.profile, collections, admin).await?)
}

/// Whether the caller sees any collection, as [`box_sets`] lists them:
/// without their covers.
async fn any_box_set(jellyfin: &Jellyfin, caller: &Caller, visible: &[&Library]) -> JfResult<bool> {
    let (catalog, access) = (&jellyfin.inner.catalog, &caller.limits.access);
    for seen in visible {
        let mut collections = catalog.library_collections(seen.id).await?;
        collections.retain(|c| c.builtin.is_none());
        // An administrator sees every one: nothing need be counted.
        let all = caller.token.role.is_admin() && !collections.is_empty();
        if all || catalog.any_collection_shown(access, caller.token.profile, &collections).await? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The box set `id`, if the caller sees it: in a library it sees, as
/// [`box_sets`] says (an empty one only by an administrator, unless only
/// its rule about the person looking empties it).
async fn box_set(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<(Collection, CollectionLook)>> {
    let catalog = &jellyfin.inner.catalog;
    let Some(collection) = catalog.collection(id).await? else { return Ok(None) };
    let seen = crate::items::libraries(jellyfin, caller).await?.iter().any(|l| l.id == collection.library);
    if !seen || collection.builtin.is_some() {
        return Ok(None);
    }
    Ok(shown(jellyfin, caller, vec![collection]).await?.pop())
}

/// A collection or a box set a picture is asked of without a token.
enum Shared<'a> {
    Collection(&'a Collection),
    BoxSet(Uuid),
}

impl Shared<'_> {
    /// Whether what a profile sees of it depends on more than its access:
    /// a rule about the person looking.
    fn by_person(&self) -> bool {
        matches!(self, Self::Collection(c) if c.rule.as_ref().is_some_and(catalog::SmartRule::for_the_viewer))
    }

    /// Whether `profile`, with `access`, is shown it, and so given its id.
    async fn shown(&self, jellyfin: &Jellyfin, profile: Uuid, access: &Access) -> JfResult<bool> {
        let catalog = &jellyfin.inner.catalog;
        match self {
            Self::Collection(collection) => Ok(catalog.collection_shown_to(access, profile, collection).await?),
            Self::BoxSet(id) => Ok(catalog.box_set(access, *id, false).await?.is_some()),
        }
    }
}

/// What every profile that's shown `shared` sees: what a picture of it may
/// hold for a request that doesn't say whose it is. Its id is given only to
/// those profiles' apps, so one it isn't shown to doesn't count, and nothing
/// is seen when it's shown to none.
async fn all_shown(jellyfin: &Jellyfin, shared: Shared<'_>) -> JfResult<Access> {
    let mut all: Option<Access> = None;
    let mut not_shown: Vec<Access> = Vec::new();
    for profile in jellyfin.inner.accounts.every_profile().await? {
        let access = jellyfin.effective(profile, false).await?.access;
        // One that sees all of what's left takes nothing away, whether it's
        // shown it or not.
        if all.as_ref().is_some_and(|all| all.within(&access)) || (!shared.by_person() && not_shown.contains(&access)) {
            continue;
        }
        if access.is_everything() || shared.shown(jellyfin, profile, &access).await? {
            all = Some(narrowed(all, &access));
        } else {
            not_shown.push(access);
        }
    }
    Ok(all.unwrap_or_else(Access::nothing))
}

/// `all`, what every profile so far sees, less what one with `access` doesn't.
pub(crate) fn narrowed(all: Option<Access>, access: &Access) -> Access {
    match all {
        Some(all) if all.within(access) => all,
        Some(all) => all.and(access),
        None => access.clone(),
    }
}

/// A cover's tag, as a listing gives it for `owner`: a composed one's keyed
/// for the owner, any other its picture's.
pub(crate) fn cover_tag(jellyfin: &Jellyfin, owner: Uuid, cover: &Cover) -> String {
    match cover {
        Cover::Composed(composed) => jellyfin.inner.keys.cover_tag(owner, &composed.key),
        Cover::Own(picture) | Cover::Work(_, picture) => crate::items::tag(&picture.hash),
    }
}

/// Keeps the composed covers among `covers`, so a tag given for one opens
/// it without a token.
async fn remember<'a>(jellyfin: &Jellyfin, covers: impl Iterator<Item = &'a Cover>) -> JfResult<()> {
    let composed: Vec<&ComposedCover> =
        covers.filter_map(|c| if let Cover::Composed(composed) = c { Some(composed) } else { None }).collect();
    Ok(jellyfin.inner.catalog.remember_covers(&composed).await?)
}

/// A collection as a `BoxSet`: its cover as the caller sees it (none when
/// it holds nothing for it), and its backdrop.
fn box_set_item(jellyfin: &Jellyfin, collection: &Collection, look: &CollectionLook) -> Item {
    let cover = look.shown_poster();
    let shape = cover.map(|c| metadata::cover::shape(c, "poster"));
    let mut item = Folder {
        id: collection.id,
        name: collection.title.clone(),
        kind: "BoxSet",
        collection_type: None,
        media_type: "Unknown",
        overview: collection.summary.clone(),
        parent: Some(jellyfin.inner.keys.collections_view()),
        children: Some(look.count),
        poster: shape.as_ref(),
        poster_tag: cover.map(|c| cover_tag(jellyfin, collection.id, c)),
        created: Some(collection.created),
    }
    .item(jellyfin);
    item.backdrop_image_tags = Some(look.backdrop.iter().map(|b| cover_tag(jellyfin, collection.id, b)).collect());
    item
}

/// `/Items/{id}/Collections`: the collections put together by hand that hold
/// a title, by title, then the box set it's in, as the caller sees each;
/// none for anything but a title it sees.
async fn holding(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let work = jellyfin.item_named(caller.token.id, &id).ok_or(JfError::NotFound)?.id;
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    if !catalog.sees(access, work).await? {
        return Ok(Json(QueryResult::all(Vec::new())));
    }
    let mut collections = Vec::new();
    for id in catalog.collections_of_work(access, work).await? {
        collections.extend(catalog.collection(id).await?);
    }
    let found = shown(&jellyfin, &caller, collections).await?;
    // Listed where the Box sets view lists it.
    let set = catalog.work_box_set(access, work).await?.filter(|v| v.have >= BOX_SET_LISTED_FROM);
    let covers = found.iter().filter_map(|(_, look)| look.poster.as_ref());
    remember(&jellyfin, covers.chain(set.iter().filter_map(|v| v.cover.as_ref()))).await?;
    let items = found.iter().map(|(collection, look)| box_set_item(&jellyfin, collection, look));
    let items = items.chain(set.iter().map(|v| tmdb_box_set_item(&jellyfin, v))).collect();
    Ok(Json(crate::items::paged(items, &q)))
}

/// The box sets (TMDB's film series) the caller sees in the Box sets view:
/// with two films it may see, hidden ones never, by name; with a `term`,
/// those it finds.
async fn tmdb_box_sets(jellyfin: &Jellyfin, caller: &Caller, term: Option<&str>) -> JfResult<Vec<BoxSetView>> {
    let (catalog, access) = (&jellyfin.inner.catalog, &caller.limits.access);
    Ok(catalog.box_sets_seen(access, false, BOX_SET_LISTED_FROM, term).await?)
}

/// The box set `id` as the caller sees it, if it sees a film of it.
async fn tmdb_box_set(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<Option<BoxSetView>> {
    Ok(jellyfin.inner.catalog.box_set(&caller.limits.access, id, false).await?)
}

fn tmdb_box_set_item(jellyfin: &Jellyfin, view: &BoxSetView) -> Item {
    let shape = view.cover.as_ref().map(|c| metadata::cover::shape(c, "poster"));
    let mut item = Folder {
        id: view.set.id,
        name: view.set.name.clone(),
        kind: "BoxSet",
        collection_type: None,
        media_type: "Unknown",
        overview: view.set.summary.clone(),
        parent: Some(jellyfin.inner.keys.box_sets_view()),
        children: Some(i64::try_from(view.have).unwrap_or(i64::MAX)),
        poster: shape.as_ref(),
        poster_tag: view.cover.as_ref().map(|c| cover_tag(jellyfin, view.set.id, c)),
        created: Some(view.set.created),
    }
    .item(jellyfin);
    item.backdrop_image_tags = Some(view.backdrop.iter().map(|b| cover_tag(jellyfin, view.set.id, b)).collect());
    item
}

async fn tmdb_box_set_items(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> JfResult<Vec<Item>> {
    let views = tmdb_box_sets(jellyfin, caller, search_term(q).as_deref()).await?;
    remember(jellyfin, views.iter().filter_map(|v| v.cover.as_ref())).await?;
    Ok(views.iter().map(|view| tmdb_box_set_item(jellyfin, view)).collect())
}

/// A picture of a collection's, a box set's or a playlist's (`kind`:
/// `poster` or `backdrop`), when `id` is one: `None` for anything else,
/// `Err` when it's one without that picture for the caller. With whether
/// it was asked for by the tag it has now.
///
/// - **With a token**: as the caller's profile sees it.
/// - **Without one, with a `tag`** this server gave for this one's composed
///   cover: that cover.
/// - **Without either**: the chosen poster (a box set's TMDB's after it),
///   else the cover composed of works that every profile it's shown to sees
///   ([`all_shown`]), else none; the same for backdrops. A playlist is
///   shown to its own profile alone: its cover is as that profile sees it.
pub(crate) async fn list_picture(
    jellyfin: &Jellyfin,
    caller: Option<&Caller>,
    id: Uuid,
    kind: &str,
    q: &Q,
) -> JfResult<Option<(Cover, bool)>> {
    let catalog = &jellyfin.inner.catalog;
    let asked_tag = q.get("tag");
    let collection = catalog.collection(id).await?;
    let entry = match collection {
        Some(_) => None,
        None => catalog.box_set_entry(id).await?,
    };
    let owner = match (&collection, &entry) {
        (None, None) => catalog.playlist_owner(id).await?,
        _ => None,
    };
    if collection.is_none() && entry.is_none() && owner.is_none() {
        return Ok(None);
    }
    // A hidden box set is an administrator's alone: nothing without a token.
    if caller.is_none() && entry.as_ref().is_some_and(|e| e.hidden) {
        return Err(JfError::NotFound);
    }
    // A composed cover named by a tag given for this one.
    if caller.is_none()
        && kind == "poster"
        && let Some(key) = asked_tag.and_then(|t| jellyfin.inner.keys.cover_of_tag(id, t))
        && let Some((cover, _)) = catalog.composed_cover(key).await?
    {
        return Ok(Some((Cover::Composed(cover), true)));
    }
    // A collection's own picture is the same whoever asks: what each profile
    // sees isn't looked at.
    if caller.is_none()
        && let Some(collection) = &collection
        && let Some(art) = catalog.collection_art(&[collection.id]).await?.remove(&collection.id)
        && let Some(ArtChoice::Own { picture, .. }) = match kind {
            "poster" => Some(art.poster),
            "backdrop" => Some(art.backdrop),
            _ => None,
        }
    {
        let tagged = asked_tag.is_some_and(|t| t == crate::items::tag(&picture.hash));
        return Ok(Some((Cover::Own(picture), tagged)));
    }
    // Nor for a box set's own, or TMDB's, unless a film's is chosen over it.
    let (set_picture, film_chosen) = match (caller, &entry) {
        (None, Some(_)) => catalog.box_set_own_picture(id, kind).await?,
        _ => (None, false),
    };
    if !film_chosen && let Some(picture) = &set_picture {
        let tagged = asked_tag.is_some_and(|t| t == crate::items::tag(&picture.hash));
        return Ok(Some((Cover::Own(picture.clone()), tagged)));
    }
    if collection.is_some() || entry.is_some() {
        let (access, profile) = match caller {
            Some(caller) => (caller.limits.access.clone(), caller.token.profile),
            None => {
                let shared = collection.as_ref().map_or(Shared::BoxSet(id), Shared::Collection);
                (all_shown(jellyfin, shared).await?, Uuid::nil())
            }
        };
        let cover = if let Some(collection) = collection {
            if !access.sees_library(collection.library) && caller.is_some() {
                return Err(JfError::NotFound);
            }
            let look = catalog
                .collection_looks(&access, profile, std::slice::from_ref(&collection))
                .await?
                .remove(&id)
                .unwrap_or_default();
            // One hidden from a token's profile (empty for it) shows none.
            let admin = caller.is_some_and(|c| c.token.role.is_admin());
            if caller.is_some() && !catalog.collection_shown(&access, profile, &collection, look.count, admin).await? {
                return Err(JfError::NotFound);
            }
            match kind {
                "poster" => look.shown_poster().cloned(),
                "backdrop" => look.backdrop,
                _ => None,
            }
        } else {
            let hidden_too = caller.is_some_and(|c| c.token.role.is_admin());
            let view = catalog.box_set(&access, id, hidden_too).await?;
            // Without a token, a box set shown to nobody still shows TMDB's
            // over a film's; one a token's profile doesn't see shows none.
            match (view, caller) {
                (Some(view), _) => match kind {
                    "poster" => view.cover,
                    "backdrop" => view.backdrop,
                    _ => None,
                },
                (None, Some(_)) => return Err(JfError::NotFound),
                (None, None) => set_picture.map(Cover::Own),
            }
        };
        let cover = cover.ok_or(JfError::NotFound)?;
        let tagged = asked_tag.is_some_and(|t| t == cover_tag(jellyfin, id, &cover));
        return Ok(Some((cover, tagged)));
    }
    let Some(owner) = owner else { return Ok(None) };
    if kind != "poster" || caller.is_some_and(|c| c.token.profile != owner) {
        return Err(JfError::NotFound);
    }
    let access = match caller {
        Some(caller) => caller.limits.access.clone(),
        None => jellyfin.effective(owner, false).await?.access,
    };
    let Some(playlist) = catalog.playlist(owner, id).await? else { return Err(JfError::NotFound) };
    let entries = catalog.playlist_entries(&access, &playlist).await?;
    let cover = catalog.playlist_covers(&access, &[(id, entries)]).await?.remove(&id);
    let cover = cover.map(Cover::Composed).ok_or(JfError::NotFound)?;
    let tagged = asked_tag.is_some_and(|t| t == cover_tag(jellyfin, id, &cover));
    Ok(Some((cover, tagged)))
}

/// Whether `id` is a box set (TMDB's): changed only in the web client.
async fn is_tmdb_box_set(jellyfin: &Jellyfin, id: Uuid) -> JfResult<bool> {
    Ok(id == jellyfin.inner.keys.box_sets_view() || jellyfin.inner.catalog.box_set_entry(id).await?.is_some())
}

/// `playlists` of the caller's, each with its cover as the caller sees it.
async fn as_items(jellyfin: &Jellyfin, caller: &Caller, playlists: &[Playlist]) -> JfResult<Vec<Item>> {
    let (catalog, access) = (&jellyfin.inner.catalog, &caller.limits.access);
    let mut entries = Vec::with_capacity(playlists.len());
    for playlist in playlists {
        entries.push((playlist.id, catalog.playlist_entries(access, playlist).await?));
    }
    let covers = catalog.playlist_covers(access, &entries).await?;
    let covers: HashMap<Uuid, Cover> = covers.into_iter().map(|(id, cover)| (id, Cover::Composed(cover))).collect();
    remember(jellyfin, covers.values()).await?;
    let item = |(playlist, (_, entries)): (&Playlist, &(Uuid, Vec<_>))| {
        let cover = covers.get(&playlist.id);
        let shape = cover.map(|c| metadata::cover::shape(c, "poster"));
        Folder {
            id: playlist.id,
            name: playlist.title.clone(),
            kind: "Playlist",
            collection_type: None,
            media_type: "Video",
            overview: None,
            parent: Some(jellyfin.inner.keys.playlists_view()),
            children: Some(i64::try_from(entries.len()).unwrap_or(i64::MAX)),
            poster: shape.as_ref(),
            poster_tag: cover.map(|c| cover_tag(jellyfin, playlist.id, c)),
            created: Some(playlist.created),
        }
        .item(jellyfin)
    };
    Ok(playlists.iter().zip(&entries).map(item).collect())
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
        poster_tag: None,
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
pub(crate) async fn views(jellyfin: &Jellyfin, caller: &Caller, visible: &[&Library]) -> JfResult<Vec<Item>> {
    let mut views = Vec::new();
    if any_box_set(jellyfin, caller, visible).await? {
        views.push(collections_view(jellyfin).await);
    }
    if !tmdb_box_sets(jellyfin, caller, None).await?.is_empty() {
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
        remember(jellyfin, view.cover.iter()).await?;
        return Ok(Some(tmdb_box_set_item(jellyfin, &view)));
    }
    if let Some((collection, look)) = box_set(jellyfin, caller, id).await? {
        remember(jellyfin, look.poster.iter()).await?;
        return Ok(Some(box_set_item(jellyfin, &collection, &look)));
    }
    if let Some(playlist) = jellyfin.inner.catalog.playlist(caller.token.profile, id).await? {
        return Ok(as_items(jellyfin, caller, std::slice::from_ref(&playlist)).await?.pop());
    }
    Ok(None)
}

/// `/Items` for the Collections or Playlists view, a box set or a playlist
/// (`ParentId`), or for `IncludeItemTypes` of `BoxSet` and `Playlist`
/// alone: `None` for anything else.
pub(crate) async fn items(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> JfResult<Option<Response>> {
    let mut asked: Vec<String> = q.list("IncludeItemTypes").iter().map(|t| t.to_ascii_lowercase()).collect();
    // Swiftfin asks for these beside collections; none is ever found so.
    asked.retain(|t| t != "userview");
    let parent = q.get("ParentId").and_then(parse);
    let only_lists = !asked.is_empty() && asked.iter().all(|t| t == "boxset" || t == "playlist");
    // A library's Collections tab asks with the library as `ParentId`.
    let library = match parent {
        Some(parent) if only_lists && q.list("Ids").is_empty() => {
            crate::items::libraries(jellyfin, caller).await?.iter().find(|l| l.id == parent).map(|l| l.id)
        }
        _ => None,
    };
    let by_type = q.list("Ids").is_empty() && (parent.is_none() || library.is_some()) && only_lists;
    let keys = &jellyfin.inner.keys;
    let views = [keys.collections_view(), keys.playlists_view(), keys.box_sets_view()];
    // No collection, box set or playlist has what a filter asks of titles:
    // a genre, a year, a rating, a place in My List. None need be read.
    if parent.is_some_and(|parent| views.contains(&parent)) && browse::asks_of_titles(q) {
        return Ok(Some(lists_kept(jellyfin, caller, Vec::new(), q).into_response()));
    }
    if by_type {
        let [collections, box_sets, playlists] = of_types(jellyfin, caller, q).await;
        let mut items = collections?;
        items.extend(box_sets?);
        items.extend(playlists?);
        return Ok(Some(lists_kept(jellyfin, caller, items, q).into_response()));
    }
    let Some(parent) = parent else { return Ok(None) };
    let of_view = if parent == keys.collections_view() {
        Some(box_set_items(jellyfin, caller, None, q).await?)
    } else if parent == keys.playlists_view() {
        Some(playlist_items_of(jellyfin, caller, q).await?)
    } else if parent == keys.box_sets_view() {
        Some(tmdb_box_set_items(jellyfin, caller, q).await?)
    } else {
        None
    };
    if let Some(items) = of_view {
        return Ok(Some(lists_kept(jellyfin, caller, items, q).into_response()));
    }
    if let Some(view) = tmdb_box_set(jellyfin, caller, parent).await? {
        // The films it may see, in release order: never one the server
        // doesn't have.
        let entries: Vec<Held> = view
            .parts
            .iter()
            .filter_map(|p| if let BoxSetPart::Here(w) = p { Some((*w, None)) } else { None })
            .take(usize::try_from(CONTENTS_AT_MOST).unwrap_or(usize::MAX))
            .collect();
        return Ok(Some(contents(jellyfin, caller, q, entries).await?.into_response()));
    }
    if let Some((collection, ..)) = box_set(jellyfin, caller, parent).await? {
        let (works, _) = jellyfin
            .inner
            .catalog
            .collection_works(&caller.limits.access, caller.token.profile, &collection, None, 0, CONTENTS_AT_MOST)
            .await?;
        let entries: Vec<Held> = works.into_iter().map(|w| (w, None)).collect();
        return Ok(Some(contents(jellyfin, caller, q, entries).await?.into_response()));
    }
    if let Some(playlist) = jellyfin.inner.catalog.playlist(caller.token.profile, parent).await? {
        let entries = entries_of(jellyfin, caller, &playlist).await?;
        return Ok(Some(contents(jellyfin, caller, q, entries).await?.into_response()));
    }
    Ok(None)
}

async fn box_set_items(jellyfin: &Jellyfin, caller: &Caller, library: Option<Uuid>, q: &Q) -> JfResult<Vec<Item>> {
    let found = box_sets(jellyfin, caller, library, q).await?;
    remember(jellyfin, found.iter().filter_map(|(_, look)| look.poster.as_ref())).await?;
    Ok(found.iter().map(|(collection, look)| box_set_item(jellyfin, collection, look)).collect())
}

async fn playlist_items_of(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> JfResult<Vec<Item>> {
    let term = search_term(q);
    let mut playlists = jellyfin.inner.catalog.playlists(caller.token.profile).await?;
    playlists.retain(|p| names(&p.title, term.as_deref()));
    as_items(jellyfin, caller, &playlists).await
}

/// The collections, the box sets and the playlists `IncludeItemTypes` asks
/// for, titles with them or not: every one the caller sees, or with a library
/// as `ParentId` its collections alone, as its Collections tab asks, and none
/// with any other parent. None either where a filter asks for what only
/// titles have ([`browse::asks_of_titles`]).
pub(crate) async fn of_types(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> [JfResult<Vec<Item>>; 3] {
    let types = q.list("IncludeItemTypes");
    let asks = |name: &str| !browse::asks_of_titles(q) && types.iter().any(|t| t.eq_ignore_ascii_case(name));
    let library = q.get("ParentId").and_then(parse);
    let (sets, playlists) = (asks("BoxSet"), library.is_none() && asks("Playlist"));
    let none = || Ok(Vec::new());
    let (collections, box_sets, playlists) = tokio::join!(
        async { if sets { box_set_items(jellyfin, caller, library, q).await } else { none() } },
        async { if sets && library.is_none() { tmdb_box_set_items(jellyfin, caller, q).await } else { none() } },
        async { if playlists { playlist_items_of(jellyfin, caller, q).await } else { none() } },
    );
    [collections, box_sets, playlists]
}

/// Collections, box sets and playlists as `/Items` lists them, to be paged.
pub(crate) struct Listed {
    items: Vec<(Uuid, Item)>,
    /// What's left out of a shuffle past where it's paged from.
    except: HashSet<Uuid>,
}

impl Listed {
    /// `items`, found by name already, of those `MediaTypes` keeps (a
    /// playlist is `Video`, a collection or a box set `Unknown`) and those
    /// whose name starts as asked, with a picture asked for (`ImageTypes`)
    /// or not left out by id. The nearest to a search first, then by each of
    /// `SortBy`'s sorts in turn, whichever of the three each is, and those
    /// alike by name; in their order without either.
    pub(crate) fn of(jellyfin: &Jellyfin, caller: &Caller, mut items: Vec<Item>, q: &Q) -> Self {
        items.retain(|i| wants_media(q, i.media_type()));
        let pictures = browse::having_of(q).map(|having| having.pictures).unwrap_or_default();
        items.retain(|i| pictures.is_empty() || i.has_picture(&pictures));
        // By their sort names, as titles are.
        let bounds = name_bounds(q);
        items.retain(|i| bounds.keep(&catalog::sort_title(i.name())));
        let mut items: Vec<(Uuid, Item)> = items.into_iter().filter_map(|i| Some((parse(i.hex_id())?, i))).collect();
        let mut sorts = browse::sorts_of(q);
        let random = sorts.pop_if(|(sort, _)| *sort == WorksSort::Random).is_some();
        // By name in a search, or for a sort the catalog doesn't have, as
        // titles are.
        let term = search_term(q);
        let by_name = term.is_some() || q.list("SortBy").iter().any(|s| !s.eq_ignore_ascii_case("Default"));
        if browse::none_asked(&sorts) && !random && by_name {
            sorts.push((WorksSort::Name, browse::first_descends(q)));
        }
        let mut except: HashSet<Uuid> = ids_of(q, "ExcludeItemIds").into_iter().collect();
        if !random || start_index(q) == 0 {
            items.retain(|(id, _)| !except.contains(id));
            except.clear();
        }
        if random {
            browse::shuffle(&mut items, browse::seed_for(jellyfin, caller, q), |(id, _)| *id);
        } else if !sorts.is_empty() {
            items.sort_by_cached_key(|(id, i)| (catalog::sort_title(i.name()), *id));
        }
        // The last first: what's alike by one stays as those after it have it.
        for (sort, descending) in sorts.iter().rev() {
            items.sort_by(|(_, a), (_, b)| {
                let order = a.sort_key(*sort).sql_cmp(&b.sort_key(*sort));
                if *descending { order.reverse() } else { order }
            });
        }
        // The nearest to a search before all of them, by sort name too, as
        // titles are.
        if let Some(term) = term {
            items.sort_by_cached_key(|(_, i)| {
                let sorted = catalog::sort_title(i.name());
                catalog::nearest_key("list", [i.name(), &sorted], &term)
            });
        }
        Self { items, except }
    }

    /// How many there are, those still to be left out of a shuffle too.
    pub(crate) fn total(&self) -> usize {
        self.items.len()
    }

    /// `limit` of them from `start`, and how many there are.
    pub(crate) fn page(self, start: usize, limit: usize) -> (Vec<Item>, usize) {
        let (page, total) = browse::page_of(self.items, &self.except, start, limit, |(id, _)| *id);
        (page.into_iter().map(|(_, item)| item).collect(), total)
    }
}

/// The page asked for of `items`, as [`Listed`] has them.
fn lists_kept(jellyfin: &Jellyfin, caller: &Caller, items: Vec<Item>, q: &Q) -> Json<QueryResult<Item>> {
    let start = start_index(q);
    let (page, total) = Listed::of(jellyfin, caller, items, q).page(start, page_limit(q));
    Json(QueryResult::new(page, total, start))
}

/// The kinds `/Items` keeps of what a collection, a box set or a playlist
/// holds.
struct Kept {
    /// By `IncludeItemTypes`, `ExcludeItemTypes`, `MediaTypes` and
    /// `Filters`' `IsFolder` and `IsNotFolder`.
    kinds: Vec<&'static str>,
    /// With `Recursive`, the seasons and episodes of the shows held too.
    opened: bool,
}

impl Kept {
    /// `None` when nothing is asked: all of it, the shows as shows.
    fn of(q: &Q) -> Option<Self> {
        let asked = kinds_of_media(q).is_some() || asks_episodes(q);
        if !asked && excluded(q).is_empty() && of_folders(q).is_none() {
            return None;
        }
        let kinds = listed_kinds(q, &["movie", "show", "episode"]);
        // Without either, no show's episodes are read.
        let within = kinds.iter().any(|kind| matches!(*kind, "season" | "episode"));
        Some(Self { kinds, opened: asked && within && q.flag("Recursive") == Some(true) })
    }
}

/// `/Items` of works a list holds, in its order, each with its playlist
/// entry's id where it has one: a page of those asked for, sorted when
/// that's asked for too.
async fn contents(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    entries: Vec<Held>,
) -> JfResult<Json<QueryResult<Item>>> {
    let sorted = browse::asks_held(q);
    let (kinds, held, total) = match Kept::of(q) {
        None if !sorted => return page_of(jellyfin, caller, q, entries).await,
        None => (LISTED_KINDS.to_vec(), entries, 0),
        Some(Kept { kinds, opened }) => {
            let works: Vec<Uuid> = entries.iter().map(|(work, _)| *work).collect();
            // Sorted, all of it, then paged.
            let (offset, limit) =
                if sorted { (0, catalog::QUERIED_AT_MOST) } else { offset_and_limit(q, LIMIT_AT_MOST) };
            let access = &caller.limits.access;
            let (found, total) =
                jellyfin.inner.catalog.works_within(access, &works, &kinds, opened, offset, limit).await?;
            let entry = |place: usize| entries.get(place).and_then(|(_, entry)| *entry);
            let held = found.into_iter().map(|(place, work)| (work, entry(place))).collect();
            (kinds, held, usize::try_from(total).unwrap_or(0))
        }
    };
    let (page, total) = if sorted { browse::held(jellyfin, caller, q, kinds, held).await? } else { (held, total) };
    listed(jellyfin, caller, q, page, total).await
}

/// The page of `entries` asked for, in their order, whatever else is.
async fn page_of(jellyfin: &Jellyfin, caller: &Caller, q: &Q, entries: Vec<Held>) -> JfResult<Json<QueryResult<Item>>> {
    let total = entries.len();
    let page = entries.into_iter().skip(start_index(q)).take(page_limit(q)).collect();
    listed(jellyfin, caller, q, page, total).await
}

/// A page of a list, of `total`, as its items.
async fn listed(
    jellyfin: &Jellyfin,
    caller: &Caller,
    q: &Q,
    page: Vec<Held>,
    total: usize,
) -> JfResult<Json<QueryResult<Item>>> {
    let ids: Vec<Uuid> = page.iter().map(|(w, _)| *w).collect();
    let built = build(jellyfin, caller, named(jellyfin, caller, &ids).await?, Fields::of(q)).await?;
    let built: HashMap<Uuid, Item> = built.into_iter().filter_map(|i| Some((parse(i.hex_id())?, i))).collect();
    let items = page
        .into_iter()
        .filter_map(|(work, entry)| {
            let item = built.get(&work)?.clone();
            Some(match entry {
                Some(entry) => item.in_playlist(entry),
                None => item,
            })
        })
        .collect();
    Ok(Json(QueryResult::new(items, total, start_index(q))))
}

/// The entries of `playlist` the caller sees, in its order.
async fn entries_of(jellyfin: &Jellyfin, caller: &Caller, playlist: &Playlist) -> JfResult<Vec<Held>> {
    let entries = jellyfin.inner.catalog.playlist_entries(&caller.limits.access, playlist).await?;
    Ok(entries.into_iter().map(|e| (e.work, Some(e.id))).collect())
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

pub(crate) fn ids_of(q: &Q, name: &str) -> Vec<Uuid> {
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
/// the library `parentId` names, its first work's or the only eligible library.
async fn create_collection(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<Created>> {
    manager(&caller)?;
    let parent = q.first("parentId");
    let parent_id = parent.and_then(parse);
    // Box sets are TMDB's: none is made here.
    if parent_id.is_some_and(|p| p == jellyfin.inner.keys.box_sets_view()) {
        return Err(JfError::Forbidden);
    }
    let catalog = &jellyfin.inner.catalog;
    let works = ids_of(&q, "ids");
    let libraries = crate::items::libraries(&jellyfin, &caller).await?;
    let eligible = |id: &Uuid| libraries.iter().any(|l| l.id == *id);
    let library = match (parent, works.first(), libraries.as_slice()) {
        (Some(value), _, _) if !value.is_empty() => parent_id.filter(eligible),
        (_, Some(first), _) => {
            catalog.libraries_of(&caller.limits.access, *first).await?.into_iter().map(|l| l.id).find(eligible)
        }
        // Only omitted parameters qualify. ids_of discards malformed IDs.
        (None, None, [only]) if q.first("ids").is_none() => Some(only.id),
        _ => None,
    }
    .ok_or(JfError::BadRequest("jellyfin.collectionLibrary"))?;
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
/// its works, all of them in that order, saved together or not at all.
/// Sharing it answers `400`: a playlist is its profile's alone.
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
    let (access, profile) = (&caller.limits.access, caller.token.profile);
    let name = body.str("Name");
    // Both together, or neither: a name refused leaves its works as they were.
    if let Some(serde_json::Value::Array(ids)) = body.get("Ids") {
        let works: Vec<Uuid> = ids.iter().filter_map(|v| v.as_str().and_then(parse)).collect();
        if playlist.smart() {
            return Err(JfError::BadRequest("catalog.playlists.smart"));
        }
        let entries = catalog.playlist_entries(access, &playlist).await?;
        let old: Vec<Uuid> = entries.iter().map(|e| e.id).collect();
        catalog.replace_playlist_entries(access, profile, playlist.id, &old, &works, name).await.map_err(refused)?;
    } else if name.is_some() {
        catalog.change_playlist(access, profile, playlist.id, name, None).await.map_err(refused)?;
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
    // Its own route takes no filters or sorts, as in Jellyfin.
    let entries = entries_of(&jellyfin, &caller, &playlist).await?;
    page_of(&jellyfin, &caller, &q, entries).await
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
