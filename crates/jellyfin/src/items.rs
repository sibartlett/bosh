//! Browsing (jellyfin.md#what-maps-to-what): the profile's movie and show
//! libraries as views, their movies and shows, a show's seasons and
//! episodes ([`crate::shows`]), an item with its media sources and the
//! profile's watch state, Continue Watching, Latest, and pictures.
//!
//! Movies, shows and episodes here are listed by the catalog's query, with
//! `/Items`' filters and sorts in it ([`crate::browse`]); seasons, missing
//! episodes and a show's children are gathered from their shows, filtered
//! and sorted here, and paged by `StartIndex` and `Limit`. Music comes with
//! phase 1c.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use catalog::{EpisodesOf, PeopleData, PersonDetail, SortKey, WorksSort};
use serde::Serialize;
use uuid::Uuid;

use crate::browse;
use crate::client::Q;
use crate::erased::{erased, get};
use crate::ids::{hex, parse};
use crate::play::Named;
use crate::shows::{self, Episode, Tree};
use crate::users::iso;
use crate::{Caller, Jellyfin, JfError, JfResult};

mod asked;
mod gather;
mod images;
mod libraries;
mod sources;

pub(crate) use asked::{
    LIMIT_AT_MOST, LISTED_KINDS, Traits, asks_episodes, channel_bounds, excluded, filters_titles, kinds,
    kinds_of_media, listed_kinds, live_kind, name_bounds, of_folders, of_works_only, offset_and_limit, page_limit,
    paged, query_only, search_term, start_index, subtitle_languages, wants_media,
};
use asked::{media_of, wants};
pub(crate) use gather::{Listed, Listing, found, named};
use images::{Pictures, aspect, image, image_at, named_image, named_image_at};
pub(crate) use images::{picture_kind, tag};
use libraries::{as_views, grouping_options, live_view, media_folders, user_views, views, virtual_folders};
pub(crate) use libraries::{libraries, libraries_in_order};
use sources::sources;
pub(crate) use sources::{MediaSource, Stream, TrickplayInfo, media_source, stream_title};

/// Jellyfin counts time in ticks of 100 nanoseconds.
pub(crate) const TICKS_PER_MS: i64 = 10_000;
/// Continue Watching's length, unless `Limit` says.
const RESUME: usize = 50;
/// Latest's length, unless `Limit` says, and its most.
const LATEST: usize = 20;
const LATEST_AT_MOST: usize = 100;
/// The newest episodes of a library Latest reads to group by show.
const LATEST_EPISODES_READ: u32 = 500;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userviews", get(views))
        .route("/users/{user}/views", get(user_views))
        .route("/userviews/groupingoptions", get(grouping_options))
        .route("/users/{user}/groupingoptions", get(grouping_options))
        .route("/library/virtualfolders", get(virtual_folders))
        .route("/library/mediafolders", get(media_folders))
        .route("/items", get(items))
        .route("/users/{user}/items", get(user_items))
        .route("/items/{id}", get(item).delete(erased(delete_item)))
        .route("/users/{user}/items/{id}", get(user_item))
        .route("/useritems/resume", get(resume))
        .route("/users/{user}/items/resume", get(user_resume))
        .route("/items/latest", get(latest))
        .route("/users/{user}/items/latest", get(user_latest))
        .route("/items/{id}/specialfeatures", get(empty_array))
        .route("/users/{user}/items/{id}/specialfeatures", get(empty_array))
        .route("/items/{id}/localtrailers", get(empty_array))
        .route("/users/{user}/items/{id}/localtrailers", get(empty_array))
        .route("/items/{id}/thememedia", get(empty_array))
        // Nothing plays before a title.
        .route("/items/{id}/intros", get(crate::recordings::none))
        .route("/users/{user}/items/{id}/intros", get(crate::recordings::none))
        .route("/items/{id}/ancestors", get(ancestors))
        .route("/items/{id}/images/{kind}", get(image).head(erased(image)))
        .route("/items/{id}/images/{kind}/{index}", get(image_at).head(erased(image_at)))
        .route("/persons/{name}/images/{kind}", get(named_image).head(erased(named_image)))
        .route("/persons/{name}/images/{kind}/{index}", get(named_image_at).head(erased(named_image_at)))
}

/// Jellyfin's list answer.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct QueryResult<T> {
    items: Vec<T>,
    total_record_count: usize,
    start_index: usize,
}

impl<T> QueryResult<T> {
    pub(crate) fn new(items: Vec<T>, total_record_count: usize, start_index: usize) -> Self {
        Self { items, total_record_count, start_index }
    }

    /// The same page, of what `to` makes of each item.
    pub(crate) fn map<U>(self, to: impl FnMut(T) -> U) -> QueryResult<U> {
        QueryResult::new(self.items.into_iter().map(to).collect(), self.total_record_count, self.start_index)
    }

    pub(crate) fn all(items: Vec<T>) -> Self {
        Self { total_record_count: items.len(), items, start_index: 0 }
    }

    /// Its items, and how many there are in all.
    pub(crate) fn into_parts(self) -> (Vec<T>, usize) {
        (self.items, self.total_record_count)
    }
}

/// What the profile's watch state on an item is, as apps read it.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct UserData {
    playback_position_ticks: i64,
    play_count: i64,
    is_favorite: bool,
    played: bool,
    key: String,
    item_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_played_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    played_percentage: Option<f64>,
    /// A show's or season's episodes here not yet watched.
    #[serde(skip_serializing_if = "Option::is_none")]
    unplayed_item_count: Option<i64>,
    /// The profile's own rating, 1 to 10.
    #[serde(skip_serializing_if = "Option::is_none")]
    rating: Option<f64>,
    /// The rating as a like (7 and above) or a dislike.
    #[serde(skip_serializing_if = "Option::is_none")]
    likes: Option<bool>,
}

impl UserData {
    /// With the profile's own marks on the work: in My List (a
    /// favorite), and its rating (jellyfin.md, My List and Rating).
    pub(crate) fn with_own(mut self, data: Option<&PeopleData>) -> Self {
        self.is_favorite = data.is_some_and(|d| d.listed.is_some());
        let rating = data.and_then(|d| d.rating);
        self.rating = rating.map(|r| r as f64);
        self.likes = rating.map(|r| r >= LIKED_FROM);
        self
    }
}

/// The rating a like is kept as (jellyfin.md, Rating).
pub(crate) const LIKE: i64 = 10;
/// The rating a dislike is kept as.
pub(crate) const DISLIKE: i64 = 2;
/// The least rating read as a like.
pub(crate) const LIKED_FROM: i64 = 7;

impl UserData {
    /// Whether apps read it as played: a show or a season by its episodes.
    pub(crate) fn played(&self) -> bool {
        self.played
    }
}

/// `work`'s user data as an item of it carries: a show's and a season's
/// played by their episodes, with the profile's My List and rating.
pub(crate) async fn item_user_data(jellyfin: &Jellyfin, caller: &Caller, work: Uuid) -> JfResult<UserData> {
    let found = named(jellyfin, caller, &[work]).await?;
    let item = build(jellyfin, caller, found, Fields::default()).await?.into_iter().next().ok_or(JfError::NotFound)?;
    item.user_data.ok_or(JfError::NotFound)
}

/// An item as Jellyfin lists it. Fields without a value are left out.
#[derive(Serialize, Debug, Clone, Default)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Item {
    name: String,
    server_id: String,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    etag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    date_created: Option<String>,
    can_delete: bool,
    can_download: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    premiere_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<i64>,
    /// A person's death.
    #[serde(skip_serializing_if = "Option::is_none")]
    end_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    taglines: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    official_rating: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    community_rating: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    genres: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    genre_items: Option<Vec<NameId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    studios: Option<Vec<NameId>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    people: Option<Vec<Person>>,
    /// A person's birthplace.
    #[serde(skip_serializing_if = "Option::is_none")]
    production_locations: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_ids: Option<BTreeMap<&'static str, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_time_ticks: Option<i64>,
    /// A show's: `Continuing` or `Ended`.
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<&'static str>,
    is_folder: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<String>,
    #[serde(rename = "Type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    collection_type: Option<&'static str>,
    media_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    location_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    video_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    play_access: Option<&'static str>,
    /// A season's number, or an episode's in its season.
    #[serde(skip_serializing_if = "Option::is_none")]
    index_number: Option<i64>,
    /// The last number a double episode's file holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    index_number_end: Option<i64>,
    /// An episode's season's number: 0 for specials.
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    season_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    season_name: Option<String>,
    /// A show's seasons, or a season's episodes, here.
    #[serde(skip_serializing_if = "Option::is_none")]
    child_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_data: Option<UserData>,
    image_tags: BTreeMap<&'static str, String>,
    pub(crate) backdrop_image_tags: Vec<String>,
    /// A season's or an episode's show's pictures, by its id.
    #[serde(skip_serializing_if = "Option::is_none")]
    series_primary_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_thumb_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_backdrop_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_backdrop_image_tags: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_logo_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_logo_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_thumb_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_thumb_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    primary_image_aspect_ratio: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_sources: Option<Vec<MediaSource>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_streams: Option<Vec<Stream>>,
    /// Seek previews by media source id, then width (jellyfin.md#trickplay):
    /// left out when none are made.
    #[serde(skip_serializing_if = "Option::is_none")]
    trickplay: Option<BTreeMap<String, BTreeMap<String, TrickplayInfo>>>,
    /// An entry's own id in a playlist, which Move and Remove name.
    #[serde(skip_serializing_if = "Option::is_none")]
    playlist_item_id: Option<String>,
}

/// A folder of works that isn't a library: the Collections and Playlists
/// views, a box set, a playlist (jellyfin.md#collections-and-playlists).
pub(crate) struct Folder<'a> {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    /// `CollectionFolder`, `ManualPlaylistsFolder`, `BoxSet` or `Playlist`.
    pub(crate) kind: &'static str,
    pub(crate) collection_type: Option<&'static str>,
    pub(crate) media_type: &'static str,
    pub(crate) overview: Option<String>,
    pub(crate) parent: Option<Uuid>,
    pub(crate) children: Option<i64>,
    /// Its cover's picture: for its shape, and its tag unless `poster_tag`
    /// says another (a composed cover's, keyed for the item).
    pub(crate) poster: Option<&'a catalog::Picture>,
    pub(crate) poster_tag: Option<String>,
    pub(crate) created: Option<i64>,
}

impl Folder<'_> {
    pub(crate) fn item(self, jellyfin: &Jellyfin) -> Item {
        let id = hex(self.id);
        let mut image_tags = BTreeMap::new();
        let primary = self.poster_tag.or_else(|| self.poster.map(|p| tag(&p.hash)));
        insert(&mut image_tags, "Primary", primary);
        let primary_image_aspect_ratio = self.poster.and_then(|p| aspect(Some(p)));
        let user_data = self.children.map(|n| folder_data(&id, n, 0));
        Item {
            sort_name: Some(catalog::sort_title(&self.name)),
            name: self.name,
            server_id: jellyfin.server_id(),
            etag: Some(id.clone()),
            date_created: self.created.map(iso),
            id,
            overview: self.overview,
            is_folder: true,
            parent_id: self.parent.map(hex),
            kind: self.kind,
            collection_type: self.collection_type,
            media_type: self.media_type,
            location_type: Some("FileSystem"),
            play_access: Some("Full"),
            child_count: self.children,
            user_data,
            image_tags,
            primary_image_aspect_ratio,
            ..Item::default()
        }
    }
}

impl Item {
    /// Whether it has a picture of one of the catalog's `kinds`.
    pub(crate) fn has_picture(&self, kinds: &[String]) -> bool {
        kinds.iter().any(|kind| match kind.as_str() {
            "poster" => self.image_tags.contains_key("Primary"),
            "backdrop" => !self.backdrop_image_tags.is_empty(),
            _ => false,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn media_type(&self) -> &'static str {
        self.media_type
    }

    /// Where a collection, a box set or a playlist is by `sort`: all of
    /// them alike but by name and by when they were made.
    pub(crate) fn sort_key(&self, sort: WorksSort) -> SortKey {
        let key = match sort {
            WorksSort::Name => self.sort_name.as_ref(),
            WorksSort::Added => self.date_created.as_ref(),
            _ => None,
        };
        key.map_or(SortKey::Null, |key| SortKey::Text(key.clone()))
    }

    /// The item's id, as apps are given it.
    pub(crate) fn hex_id(&self) -> &str {
        &self.id
    }

    /// The item as a playlist's entry `entry`.
    pub(crate) fn in_playlist(mut self, entry: Uuid) -> Self {
        self.playlist_item_id = Some(hex(entry));
        self
    }
}

/// A name and its id (`NameGuidPair`).
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct NameId {
    name: String,
    id: String,
}

impl NameId {
    /// The genre or studio (`kind`) `name`, with its id.
    pub(crate) fn new(jellyfin: &Jellyfin, kind: &str, name: &str) -> Self {
        Self { name: name.to_owned(), id: jellyfin.name_id(kind, name) }
    }
}

/// Someone credited in a work (`BaseItemPerson`).
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Person {
    name: String,
    id: String,
    /// Whom they play, or what they did.
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(rename = "Type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    primary_image_tag: Option<String>,
}

/// A credit's role as Jellyfin's `PersonKind`, and its role's words for
/// crew.
fn person_kind(role: &str) -> (&'static str, Option<&'static str>) {
    match role {
        "cast" => ("Actor", None),
        "guest" | "guest_star" => ("GuestStar", None),
        "director" => ("Director", Some("Director")),
        "writer" => ("Writer", Some("Writer")),
        "producer" => ("Producer", Some("Producer")),
        "creator" => ("Creator", Some("Creator")),
        "composer" => ("Composer", Some("Composer")),
        "author" => ("Author", Some("Author")),
        "editor" => ("Editor", Some("Editor")),
        _ => ("Unknown", None),
    }
}

/// The fields `Fields` asks for beyond those every item has.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Fields {
    pub(crate) sources: bool,
    pub(crate) trickplay: bool,
    genres: bool,
    studios: bool,
    people: bool,
    taglines: bool,
}

impl Fields {
    pub(crate) fn of(q: &Q) -> Self {
        let asked = q.list("Fields");
        let has = |name: &str| asked.iter().any(|f| f.eq_ignore_ascii_case(name));
        Self {
            sources: has("MediaSources"),
            trickplay: has("Trickplay"),
            genres: has("Genres"),
            studios: has("Studios"),
            people: has("People"),
            taglines: has("Taglines"),
        }
    }

    /// Every field, as an item opened by its id has.
    pub(crate) fn all() -> Self {
        Self { sources: true, trickplay: true, genres: true, studios: true, people: true, taglines: true }
    }
}

/// A user id in a path must be the token's profile's.
pub(crate) fn check_user(caller: &Caller, user: &str) -> JfResult<()> {
    if parse(user) == Some(caller.token.profile) { Ok(()) } else { Err(JfError::NotFound) }
}

/// `/Items`: what a library holds (`ParentId`), a show's seasons or a
/// season's episodes (`ParentId` too), every library's (`Recursive`, or a
/// filter: [`asked::searches`]), a genre's, a studio's or a person's (`ParentId`,
/// `GenreIds`, `StudioIds`, `PersonIds`), those named (`Ids`), or Live TV's
/// channels or programs (by their type, searched or not), or a search's of
/// several types ([`crate::mixed`]); the libraries without any of them.
///
/// Movies, shows and episodes here go through the catalog's query, with
/// their filters and sorts there ([`browse::query`]). Seasons, missing
/// episodes, a show's or a season's children and those named by `Ids` are
/// gathered from their shows and filtered here (`Filters`, `IsPlayed`,
/// `IsResumable`, `IsMissing`, `SearchTerm`, `NameStartsWith`,
/// `NameLessThan`, `NameStartsWithOrGreater`, `Years`, `IsMovie`,
/// `IsSeries`, `ExcludeItemIds`), sorted by [`browse::sorts_of`]'s sorts,
/// and paged by `StartIndex` and `Limit`; a filter the
/// catalog's query alone answers (`Genres`, `PersonIds` and the like)
/// keeps those named by `Ids` it keeps, and none of the others.
async fn items(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Response> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    if let Some(answer) = browse::live_items(&jellyfin, &caller, &q).await? {
        return Ok(answer);
    }
    if let Some(answer) = crate::lists::items(&jellyfin, &caller, &q).await? {
        return Ok(answer);
    }
    if let Some(found) = crate::mixed::search(&jellyfin, &caller, &q).await? {
        return Ok(Json(found).into_response());
    }
    Ok(Json(found(&jellyfin, &caller, &q).await?).into_response())
}

async fn user_items(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Response> {
    check_user(&caller, &user)?;
    items(State(jellyfin), caller, q).await
}

/// `/Items/{id}`: a movie or an episode with its media sources (by one of
/// theirs, as that version), a show, a season, a view, a person, Live TV's
/// channel, program or view, or a genre or studio.
async fn item(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>, q: Q) -> JfResult<Response> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let Named { id, copy } = jellyfin.item_named(caller.token.id, &id).ok_or(JfError::NotFound)?;
    if let Some(library) = libraries(&jellyfin, &caller).await?.iter().find(|l| l.id == id) {
        let view = as_views(&jellyfin, &[library]).await.pop().ok_or(JfError::NotFound)?;
        return Ok(Json(view).into_response());
    }
    if let Some(work) = named(&jellyfin, &caller, &[id]).await?.pop() {
        let work = Listed { version: copy, ..work };
        let item =
            build(&jellyfin, &caller, vec![work], Fields::all()).await?.into_iter().next().ok_or(JfError::NotFound)?;
        if item.media_sources.is_some() {
            crate::trickplay::opened(&jellyfin, &caller, id);
        }
        return Ok(Json(item).into_response());
    }
    if let Some(person) = browse::person(&jellyfin, &caller, id).await? {
        return Ok(Json(person).into_response());
    }
    if let Some(folder) = crate::lists::item(&jellyfin, &caller, id).await? {
        return Ok(Json(folder).into_response());
    }
    if id == crate::live_tv::view_id(&jellyfin) && crate::live_tv::has_live(&jellyfin, &caller).await? {
        return Ok(Json(live_view(&jellyfin).await).into_response());
    }
    // Live TV's trouble doesn't keep a genre or a studio from opening.
    let live = crate::live_tv::item(&jellyfin, &caller, id).await;
    if let Ok(Some(live)) = live {
        return Ok(live);
    }
    if let Some(named) = browse::genre_or_studio(&jellyfin, &caller, id).await? {
        return Ok(Json(named).into_response());
    }
    live?.ok_or(JfError::NotFound)
}

/// `/Items/{id}/Ancestors`: what a work is in, the nearest first: an
/// episode's season and show, a season's show, then the first library in
/// the profile's order that holds it, else that holds its show. Anything
/// else is in nothing here.
async fn ancestors(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<Vec<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let id = jellyfin.item_named(caller.token.id, &id).ok_or(JfError::NotFound)?.id;
    let (parent, show) = jellyfin.inner.catalog.parents(&[id]).await?.remove(&id).unwrap_or((id, id));
    // Itself first, for whether it's seen; a parent that's the show, once.
    let mut above = named(&jellyfin, &caller, &[id, parent, show]).await?;
    if above.first().is_none_or(|work| work.id != id) {
        return Ok(Json(Vec::new()));
    }
    above.remove(0);
    let mut items = build(&jellyfin, &caller, above, Fields::of(&q)).await?;
    let libraries = libraries_in_order(&jellyfin, caller.token.profile, &caller.limits.access).await?;
    // An episode with nothing here is in no library of its own.
    for work in [id, show] {
        let holding = jellyfin.inner.catalog.libraries_holding(&[work]).await?.libraries;
        if let Some(library) = libraries.iter().find(|l| holding.contains(&l.library.id)) {
            items.extend(as_views(&jellyfin, &[&library.library]).await);
            break;
        }
    }
    Ok(Json(items))
}

/// `DELETE /Items/{id}`: only a finished recording the caller sees, which
/// goes as `DELETE /LiveTv/Recordings/{id}` takes it. Nothing else is
/// deleted through this API.
async fn delete_item(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>) -> JfResult<StatusCode> {
    let id = parse(&id).ok_or(JfError::NotFound)?;
    if crate::recordings::delete_recorded(&jellyfin, &caller, id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(JfError::Forbidden)
    }
}

async fn user_item(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
    q: Q,
) -> JfResult<Response> {
    check_user(&caller, &user)?;
    item(State(jellyfin), caller, Path(id), q).await
}

/// `/UserItems/Resume`: Continue Watching's movies and episodes, the
/// latest first; with `ParentId`, a library's, a show's or a season's. All
/// are `Video`: none for `MediaTypes` of `Audio` or `Book` alone, which an
/// app's Continue Listening and Continue Reading ask for.
async fn resume(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let parent = q.get("ParentId").map(|parent| parse(parent).ok_or(JfError::NotFound)).transpose()?;
    let mut kinds = listed_kinds(&q, &["movie", "episode"]);
    kinds.retain(|kind| matches!(*kind, "movie" | "episode"));
    let start = start_index(&q);
    // An app's Home asks for each kind of media: nothing's read for those
    // there are none of.
    if kinds.is_empty() {
        return Ok(Json(QueryResult::new(Vec::new(), 0, start)));
    }
    let (offset, limit) = offset_and_limit(&q, RESUME);
    let (ids, total) = catalog.resumable(access, caller.token.profile, &kinds, parent, offset, limit).await?;
    let mut summaries = catalog.work_summaries(access, &ids).await?;
    let page = ids.iter().filter_map(|id| summaries.remove(id)).map(|w| Listed::of(w, None)).collect();
    let total = usize::try_from(total).unwrap_or(0);
    let items = build(&jellyfin, &caller, page, Fields::of(&q)).await?;
    Ok(Json(QueryResult::new(items, total, start)))
}

async fn user_resume(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    check_user(&caller, &user)?;
    resume(State(jellyfin), caller, q).await
}

/// `/Items/Latest`: what arrived last in a library (`ParentId`) or every
/// one, the latest first. A movie library's movies; a show library's
/// episodes, grouped by show as Jellyfin groups them (`GroupItems`, on
/// unless it's `false`): a show with several new episodes is listed once,
/// as its show, with how many as its `ChildCount`; one with a single new
/// episode, as that episode. With `IsPlayed`, only those played or not.
async fn latest(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<Vec<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let kinds = kinds(&q);
    let kinds = kinds.as_deref();
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let limit = q.number("Limit").and_then(|n| usize::try_from(n).ok()).unwrap_or(LATEST).min(LATEST_AT_MOST);
    let group = q.flag("GroupItems") != Some(false);
    let played = q.flag("IsPlayed");
    let mut libraries = libraries(&jellyfin, &caller).await?;
    if let Some(parent) = q.get("ParentId") {
        let parent = parse(parent).ok_or(JfError::NotFound)?;
        libraries.retain(|l| l.id == parent);
    }
    let mut found: Vec<(i64, Listed)> = Vec::new();
    // By show, across libraries.
    let mut groups: Vec<LatestGroup> = Vec::new();
    for library in &libraries {
        if library.kind == "movies" {
            if !wants(kinds, "movie") {
                continue;
            }
            let movies =
                catalog.recently_added(access, library.id, u32::try_from(LATEST_AT_MOST).unwrap_or(100)).await?;
            let ids: Vec<Uuid> = movies.iter().map(|m| m.id).collect();
            let arrivals = catalog.arrivals(access, &ids, Some(library.id)).await?;
            let data = catalog.people_data(caller.token.profile, &ids).await?;
            for movie in movies.into_iter().filter(|m| m.kind == "movie") {
                if played.is_some_and(|p| data.get(&movie.id).is_some_and(|d| d.watched) != p) {
                    continue;
                }
                found.push((arrivals.get(&movie.id).copied().unwrap_or(0), Listed::of(movie, Some(library.id))));
            }
            continue;
        }
        if !wants(kinds, "episode") && !wants(kinds, "show") {
            continue;
        }
        let rows = catalog.episodes(access, EpisodesOf::Library(library.id), true, Some(LATEST_EPISODES_READ)).await?;
        let episodes = shows::fold(rows);
        let ids: Vec<Uuid> = episodes.iter().map(|e| e.row.id).collect();
        let data = catalog.people_data(caller.token.profile, &ids).await?;
        for episode in episodes {
            if played.is_some_and(|p| data.get(&episode.row.id).is_some_and(|d| d.watched) != p) {
                continue;
            }
            if !group {
                found.push((episode.row.added.unwrap_or(0), shows::episode_listed(&episode)));
                continue;
            }
            // A show across libraries is one group: its new episodes in
            // each, an episode in two once.
            let at = episode.row.added.unwrap_or(0);
            match groups.iter_mut().find(|g| g.show == episode.row.show) {
                Some(g) => {
                    if at > g.at {
                        g.at = at;
                        g.library = library.id;
                    }
                    if !g.episodes.iter().any(|e| e.row.id == episode.row.id) {
                        g.episodes.push(episode);
                    }
                }
                None => groups.push(LatestGroup {
                    show: episode.row.show,
                    library: library.id,
                    at,
                    episodes: vec![episode],
                }),
            }
        }
    }
    let shows: Vec<Uuid> = groups.iter().filter(|g| g.episodes.len() > 1).map(|g| g.show).collect();
    let mut summaries = catalog.work_summaries(access, &shows).await?;
    for g in groups {
        if g.episodes.len() > 1 {
            if let Some(summary) = summaries.remove(&g.show) {
                let mut listed = Listed::of(summary, Some(g.library));
                listed.count = Some(i64::try_from(g.episodes.len()).unwrap_or(i64::MAX));
                found.push((g.at, listed));
            }
        } else if let Some(episode) = g.episodes.first() {
            found.push((g.at, shows::episode_listed(episode)));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    // A work in two libraries, once, where it arrived last; grouped, a
    // show once, whether as itself or an episode.
    let mut seen = HashSet::new();
    let page: Vec<Listed> = found
        .into_iter()
        .map(|(_, listed)| listed)
        .filter(|l| seen.insert(if group { l.show().unwrap_or(l.id) } else { l.id }))
        .take(limit)
        .collect();
    Ok(Json(build(&jellyfin, &caller, page, Fields::of(&q)).await?))
}

/// A show's new episodes in Latest: when the newest arrived, and in
/// which library.
struct LatestGroup {
    show: Uuid,
    library: Uuid,
    at: i64,
    episodes: Vec<Episode>,
}

async fn user_latest(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Json<Vec<Item>>> {
    check_user(&caller, &user)?;
    latest(State(jellyfin), caller, q).await
}

async fn empty_array(_caller: Caller) -> Json<[(); 0]> {
    Json([])
}

/// `works` with each season's and episode's place in its show, read
/// where its listing didn't give it; those whose show the caller doesn't
/// see are left out.
async fn places(jellyfin: &Jellyfin, caller: &Caller, works: Vec<Listed>) -> JfResult<Vec<Listed>> {
    let lacks = |w: &Listed| (w.kind == "season" && w.season.is_none()) || (w.kind == "episode" && w.episode.is_none());
    let lacking: Vec<Uuid> = works.iter().filter(|w| lacks(w)).map(|w| w.id).collect();
    if lacking.is_empty() {
        return Ok(works);
    }
    let parents = jellyfin.inner.catalog.parents(&lacking).await?;
    let mut trees: HashMap<Uuid, Option<Tree>> = HashMap::new();
    let mut placed = Vec::with_capacity(works.len());
    for work in works {
        if !lacks(&work) {
            placed.push(work);
            continue;
        }
        let Some((_, show)) = parents.get(&work.id) else { continue };
        if !trees.contains_key(show) {
            let tree = shows::tree(jellyfin, caller, *show).await?;
            trees.insert(*show, tree);
        }
        let Some(Some(tree)) = trees.get(show) else { continue };
        let found = if work.kind == "season" { tree.season_listed(work.id) } else { tree.episode_listed(work.id) };
        if let Some(mut found) = found {
            found.library = work.library;
            found.count = work.count;
            placed.push(found);
        }
    }
    Ok(placed)
}

/// A `YYYY-MM-DD` date as Jellyfin writes dates; none for less than a
/// day.
fn premiere(date: Option<&str>) -> Option<String> {
    let day = date?.get(..10)?;
    (day.len() == 10 && day.as_bytes().get(4) == Some(&b'-')).then(|| format!("{day}T00:00:00.0000000Z"))
}

/// Items for `works`, as apps read them: movies, shows, seasons and
/// episodes, with their watch state and pictures, a season's and an
/// episode's show's pictures, their age rating and audience rating, and
/// what `fields` asks for: genres, studios, people, taglines, and a movie's
/// or an episode's media sources, which are made for the caller's sign-in.
pub(crate) async fn build(
    jellyfin: &Jellyfin,
    caller: &Caller,
    works: Vec<Listed>,
    fields: Fields,
) -> JfResult<Vec<Item>> {
    let with_sources = fields.sources || fields.trickplay;
    let mut tracks = None;
    let works = places(jellyfin, caller, works).await?;
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
    let mut with_shows = ids.clone();
    for show in works.iter().filter_map(Listed::show) {
        if !with_shows.contains(&show) {
            with_shows.push(show);
        }
    }
    let facts = catalog.work_facts(&ids).await?;
    let details = catalog.work_details(&ids).await?;
    let pictures = Pictures::of(jellyfin, &with_shows).await?;
    let data = catalog.people_data(caller.token.profile, &ids).await?;
    let durations = catalog.durations(access, &ids).await?;
    let arrivals = catalog.arrivals(access, &ids, None).await?;
    let deletable = crate::recordings::deletable(jellyfin, caller, &ids).await?;
    let shows: Vec<Uuid> = works.iter().filter(|w| w.kind == "show").map(|w| w.id).collect();
    let counts = if shows.is_empty() {
        HashMap::new()
    } else {
        catalog.show_counts(access, caller.token.profile, &shows).await?
    };
    let mut items = Vec::with_capacity(works.len());
    for work in works {
        let id = hex(work.id);
        let facts = facts.get(&work.id);
        let mut item = Item {
            name: work.title.clone(),
            server_id: jellyfin.server_id(),
            id: id.clone(),
            media_type: media_of(&work.kind),
            date_created: arrivals.get(&work.id).copied().map(iso),
            sort_name: Some(work.sort_title.clone()),
            production_year: work.year,
            overview: facts.and_then(|f| f.summary.clone()),
            provider_ids: facts.map(|f| provider_ids(&f.ids)),
            parent_id: work.library.map(hex),
            play_access: Some("Full"),
            location_type: Some("FileSystem"),
            // A finished recording the caller sees: deleting it deletes
            // the recording.
            can_delete: deletable.contains(&work.id),
            official_rating: facts.and_then(|f| f.content_rating.clone()),
            community_rating: details.get(&work.id).and_then(|d| d.audience_rating),
            ..Item::default()
        };
        let detail = details.get(&work.id);
        if fields.genres {
            let genres = facts.map(|f| f.genres.clone()).unwrap_or_default();
            item.genre_items = Some(genres.iter().map(|g| NameId::new(jellyfin, "genre", g)).collect());
            item.genres = Some(genres);
        }
        if fields.studios {
            let studios = detail.map(|d| d.studios.as_slice()).unwrap_or_default();
            item.studios = Some(studios.iter().map(|s| NameId::new(jellyfin, "studio", s)).collect());
        }
        if fields.taglines {
            item.taglines = Some(detail.and_then(|d| d.tagline.clone()).into_iter().collect());
        }
        if fields.people {
            item.people = Some(people(jellyfin, work.id).await?);
        }
        match work.kind.as_str() {
            "show" => {
                let counts = counts.get(&work.id).copied().unwrap_or_default();
                item.kind = "Series";
                item.is_folder = true;
                item.original_title = facts.and_then(|f| f.original_title.clone()).filter(|t| *t != work.title);
                item.premiere_date = premiere(facts.and_then(|f| f.date.as_deref()));
                item.status = match catalog.show_facts(work.id).await?.and_then(|f| f.status).as_deref() {
                    Some("continuing") => Some("Continuing"),
                    Some("ended" | "canceled") => Some("Ended"),
                    _ => None,
                };
                // A show standing for its newest episodes counts them, as
                // Jellyfin's Latest does.
                item.child_count = Some(work.count.unwrap_or(counts.seasons));
                item.user_data = Some(folder_data(&id, counts.here, counts.watched).with_own(data.get(&work.id)));
                insert(&mut item.image_tags, "Primary", pictures.poster(work.id));
                insert(&mut item.image_tags, "Logo", pictures.logo(work.id));
                insert(&mut item.image_tags, "Thumb", pictures.thumb(work.id));
                item.backdrop_image_tags = pictures.backdrop(work.id).into_iter().collect();
                item.primary_image_aspect_ratio = aspect(pictures.posters.get(&work.id));
            }
            "season" => {
                let Some(season) = &work.season else { continue };
                item.kind = "Season";
                item.is_folder = true;
                item.index_number = Some(season.number);
                item.parent_id = Some(hex(season.show));
                item.series_id = Some(hex(season.show));
                item.series_name = Some(season.show_title.clone());
                item.overview = season.summary.clone().or(item.overview);
                item.premiere_date = premiere(season.date.as_deref());
                item.child_count = Some(season.here);
                item.user_data = Some(folder_data(&id, season.here, season.watched).with_own(data.get(&work.id)));
                if season.here == 0 {
                    item.location_type = Some("Virtual");
                }
                insert(&mut item.image_tags, "Primary", pictures.poster(work.id));
                insert(&mut item.image_tags, "Thumb", pictures.thumb(work.id));
                item.backdrop_image_tags = pictures.backdrop(work.id).into_iter().collect();
                item.primary_image_aspect_ratio = aspect(pictures.posters.get(&work.id));
                pictures.of_show(&mut item, season.show);
            }
            "episode" => {
                let Some(episode) = &work.episode else { continue };
                let row = &episode.row;
                let duration = durations.get(&work.id).copied().or(row.duration);
                item.kind = "Episode";
                item.can_download = caller.downloads() && episode.here();
                item.index_number = row.number;
                item.index_number_end = episode.end;
                item.parent_index_number = Some(row.season_number);
                item.parent_id = Some(hex(row.season));
                item.series_id = Some(hex(row.show));
                item.series_name = Some(row.show_title.clone());
                item.season_id = Some(hex(row.season));
                item.season_name = Some(row.season_title.clone());
                item.premiere_date = premiere(row.date.as_deref());
                item.run_time_ticks = duration.or(row.runtime).map(|d| d * TICKS_PER_MS);
                item.user_data = Some(user_data(&id, data.get(&work.id), duration));
                if episode.here() {
                    item.video_type = Some("VideoFile");
                } else {
                    item.location_type = Some("Virtual");
                }
                // An episode's still is its primary picture.
                insert(&mut item.image_tags, "Primary", pictures.thumb(work.id));
                item.primary_image_aspect_ratio = aspect(pictures.thumbs.get(&work.id));
                item.series_thumb_image_tag = pictures.thumb(row.show);
                pictures.of_show(&mut item, row.show);
                if (with_sources || work.version.is_some()) && episode.here() {
                    sources(jellyfin, caller, &work, fields, &mut tracks, &ids, &mut item).await?;
                }
            }
            _ => {
                let duration = durations.get(&work.id).copied();
                item.kind = "Movie";
                item.can_download = caller.downloads();
                item.original_title = facts.and_then(|f| f.original_title.clone()).filter(|t| *t != work.title);
                item.premiere_date = premiere(facts.and_then(|f| f.date.as_deref()));
                item.run_time_ticks = duration.map(|d| d * TICKS_PER_MS);
                item.video_type = Some("VideoFile");
                item.user_data = Some(user_data(&id, data.get(&work.id), duration));
                insert(&mut item.image_tags, "Primary", pictures.poster(work.id));
                item.backdrop_image_tags = pictures.backdrop(work.id).into_iter().collect();
                item.primary_image_aspect_ratio = aspect(pictures.posters.get(&work.id));
                if with_sources || work.version.is_some() {
                    sources(jellyfin, caller, &work, fields, &mut tracks, &ids, &mut item).await?;
                }
            }
        }
        items.push(item);
    }
    Ok(items)
}

/// A work's credits as Jellyfin's people: cast in order, then crew.
async fn people(jellyfin: &Jellyfin, work: Uuid) -> JfResult<Vec<Person>> {
    let credits = jellyfin.inner.catalog.credits(work).await?;
    Ok(credits
        .into_iter()
        .map(|c| {
            let (kind, crew) = person_kind(&c.role);
            let role =
                if c.role == "cast" { Some(c.character).filter(|r| !r.is_empty()) } else { crew.map(str::to_owned) };
            Person { name: c.name, id: hex(c.person), role, kind, primary_image_tag: c.photo.map(|p| tag(&p.hash)) }
        })
        .collect())
}

/// A person as an item: their photo, biography, birth, death and
/// birthplace, where known.
pub(crate) fn person_item(jellyfin: &Jellyfin, person: &PersonDetail) -> Item {
    let mut item = Item {
        name: person.name.clone(),
        server_id: jellyfin.server_id(),
        id: hex(person.id),
        sort_name: Some(person.name.to_lowercase()),
        overview: person.biography.clone(),
        premiere_date: premiere(person.born.as_deref()),
        end_date: premiere(person.died.as_deref()),
        production_locations: person.birthplace.clone().map(|b| vec![b]),
        kind: "Person",
        media_type: "Unknown",
        location_type: Some("FileSystem"),
        ..Item::default()
    };
    insert(&mut item.image_tags, "Primary", person.photo.as_ref().map(|p| tag(&p.hash)));
    item.primary_image_aspect_ratio = aspect(person.photo.as_ref());
    item
}

/// A genre or a studio (`kind`) as an item: its name and id.
pub(crate) fn name_item(jellyfin: &Jellyfin, kind: &str, name: &str) -> Item {
    Item {
        name: name.to_owned(),
        server_id: jellyfin.server_id(),
        id: jellyfin.name_id(kind, name),
        sort_name: Some(catalog::alike(name)),
        kind: if kind == "genre" { "Genre" } else { "Studio" },
        media_type: "Unknown",
        location_type: Some("FileSystem"),
        ..Item::default()
    }
}

fn insert(tags: &mut BTreeMap<&'static str, String>, kind: &'static str, tag: Option<String>) {
    if let Some(tag) = tag {
        tags.insert(kind, tag);
    }
}

/// A show's or season's watch state as apps read it: played once every
/// episode here is, and how many are left.
pub(crate) fn folder_data(id: &str, here: i64, watched: i64) -> UserData {
    let watched = watched.clamp(0, here.max(0));
    UserData {
        playback_position_ticks: 0,
        play_count: 0,
        is_favorite: false,
        played: here > 0 && watched >= here,
        key: id.to_owned(),
        item_id: id.to_owned(),
        last_played_date: None,
        played_percentage: (here > 0 && watched > 0).then(|| watched as f64 / here as f64 * 100.0),
        unplayed_item_count: Some(here.max(0) - watched),
        rating: None,
        likes: None,
    }
}

/// Provider ids as Jellyfin names them.
fn provider_ids(ids: &[(String, String)]) -> BTreeMap<&'static str, String> {
    ids.iter()
        .filter_map(|(provider, value)| {
            let name = match provider.as_str() {
                "tmdb" => "Tmdb",
                "imdb" => "Imdb",
                "tvdb" => "Tvdb",
                _ => return None,
            };
            Some((name, value.clone()))
        })
        .collect()
}

/// The watch state as apps read it: played, and the resume point where
/// there's one (a work played again has both).
pub(crate) fn user_data(id: &str, data: Option<&PeopleData>, duration: Option<i64>) -> UserData {
    let watched = data.is_some_and(|d| d.watched);
    let resume = data.and_then(|d| d.resume);
    let position = resume.map(|r| r.position).unwrap_or(0);
    let length = resume.and_then(|r| r.duration).or(duration).filter(|d| *d > 0);
    UserData {
        playback_position_ticks: position * TICKS_PER_MS,
        play_count: data.map(|d| d.times_watched).unwrap_or(0),
        is_favorite: false,
        played: watched,
        key: id.to_owned(),
        item_id: id.to_owned(),
        last_played_date: data.and_then(PeopleData::last_played).map(iso),
        played_percentage: length
            .filter(|_| position > 0)
            .map(|d| (position as f64 / d as f64 * 100.0).clamp(0.0, 100.0)),
        unplayed_item_count: None,
        rating: None,
        likes: None,
    }
    .with_own(data)
}

#[cfg(test)]
mod tests {
    use catalog::Resume;

    use super::*;

    #[test]
    fn the_watch_state_reads_as_apps_read_it() {
        let data = PeopleData {
            watched: false,
            times_watched: 0,
            last_watched: None,
            held: None,
            hidden: false,
            resume: Some(Resume { position: 600_000, duration: Some(6_000_000), updated: 1_000 }),
            listed: None,
            rating: None,
        };
        let read = user_data("ab", Some(&data), None);
        assert!(!read.is_favorite && read.likes.is_none());
        let own = PeopleData { listed: Some(5), rating: Some(6), ..data.clone() };
        let read = user_data("ab", Some(&own), None);
        assert!(read.is_favorite);
        assert_eq!((read.rating, read.likes), (Some(6.0), Some(false)), "6 isn't a like");
        let read = user_data("ab", Some(&PeopleData { rating: Some(7), ..data.clone() }), None);
        assert_eq!(read.likes, Some(true));
        assert_eq!(read.playback_position_ticks, 6_000_000_000);
        assert_eq!(read.played_percentage, Some(10.0));
        assert!(!read.played);
        let none = user_data("ab", None, Some(1000));
        assert_eq!(none.playback_position_ticks, 0);
        assert_eq!(none.played_percentage, None);
    }
}
