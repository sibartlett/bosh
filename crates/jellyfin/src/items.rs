//! Browsing (jellyfin.md#what-maps-to-what): the profile's movie and show
//! libraries as views, their movies and shows, a show's seasons and
//! episodes ([`crate::shows`]), an item with its media sources and the
//! profile's watch state, Continue Watching, Latest, and pictures.
//!
//! Movies, shows and episodes here are listed by the catalog's query, with
//! `/Items`' filters and sorts in it ([`crate::browse`]); seasons, missing
//! episodes and a show's children are gathered from their shows, filtered
//! and sorted in [`gather`], and paged by `StartIndex` and `Limit`. Music
//! comes with phase 1c.
//!
//! This file has the routes, the shapes of an item and a list, and the
//! handlers for items. The parts are what a request asks for ([`asked`]),
//! the works found for it ([`gather`]), the items written for those
//! ([`mod@build`]), their media sources ([`sources`]) and pictures
//! ([`images`]), and the libraries as views ([`mod@libraries`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use catalog::{EpisodesOf, MarkedBy, PeopleData, SortKey, WorksSort};
use serde::Serialize;
use uuid::Uuid;

use crate::browse;
use crate::client::Q;
use crate::erased::{erased, get};
use crate::ids::{hex, parse};
use crate::play::Named;
use crate::shows::{self, Episode};
use crate::{Caller, Jellyfin, JfError, JfResult};

mod asked;
mod build;
mod gather;
mod images;
mod libraries;
mod sources;

use asked::wants;
pub(crate) use asked::{
    LIMIT_AT_MOST, LISTED_KINDS, Traits, asks_episodes, channel_bounds, excluded, filters_titles, kinds,
    kinds_of_media, listed_kinds, live_kind, name_bounds, of_folders, of_works_only, offset_and_limit, page_limit,
    paged, query_only, search_term, start_index, subtitle_languages, virtual_location, wants_media,
};
pub(crate) use build::{Fields, Folder, build, item_user_data, name_item, person_item, user_data};
use gather::WALK_AT_MOST;
pub(crate) use gather::{Listed, Listing, found, named};
use images::{image, image_at, named_image, named_image_at};
pub(crate) use images::{picture_kind, tag};
use libraries::{as_views, grouping_options, live_view, media_folders, user_views, views, virtual_folders};
pub(crate) use libraries::{libraries, libraries_in_order};
use sources::Stream;
pub(crate) use sources::{MediaSource, TrickplayInfo, media_source, stream_title};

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
        .route("/items/{id}/thememedia", get(theme_media))
        // Nothing plays before a title.
        .route("/items/{id}/intros", get(intros))
        .route("/users/{user}/items/{id}/intros", get(intros))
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
    start_index: i64,
}

impl<T> QueryResult<T> {
    pub(crate) fn new(items: Vec<T>, total_record_count: usize, start_index: impl TryInto<i64>) -> Self {
        Self { items, total_record_count, start_index: start_index.try_into().unwrap_or(i64::MAX) }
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
    /// The profile's own rating, 0 to 10.
    #[serde(skip_serializing_if = "Option::is_none")]
    rating: Option<f64>,
    /// The rating as a like (6.5 and above) or a dislike.
    #[serde(skip_serializing_if = "Option::is_none")]
    likes: Option<bool>,
}

impl UserData {
    /// With the profile's own marks on the work: in My List (a
    /// favorite), and its rating (jellyfin.md, My List and Rating).
    pub(crate) fn with_own(mut self, data: Option<&PeopleData>) -> Self {
        self.is_favorite = data.is_some_and(PeopleData::is_favorite);
        self.rating = data.and_then(PeopleData::exact_rating);
        self.likes = self.rating.map(|r| r >= LIKED_FROM);
        if let Some(play) = data.map(PeopleData::play) {
            self.play_count = i64::from(play.count);
            self.playback_position_ticks = play.position_ticks;
            self.last_played_date = play.date_ticks.and_then(|ticks| {
                jiff::Timestamp::from_nanosecond(i128::from(ticks) * 100).ok().map(|at| format!("{at:.7}"))
            });
        }
        self
    }
}

/// The rating a like is kept as (jellyfin.md, Rating).
pub(crate) const LIKE: f64 = 10.0;
/// The rating a dislike is kept as.
pub(crate) const DISLIKE: f64 = 1.0;
/// The least rating read as a like.
pub(crate) const LIKED_FROM: f64 = 6.5;

/// Jellyfin counts even an empty show or season as complete.
fn all_played(here: i64, watched: i64) -> bool {
    watched >= here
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
    tags: Option<Vec<String>>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    image_tags: Option<BTreeMap<&'static str, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) backdrop_image_tags: Option<Vec<String>>,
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

impl Item {
    /// An empty map and array are distinct from disabled images.
    fn with_images() -> Self {
        Self { image_tags: Some(BTreeMap::new()), backdrop_image_tags: Some(Vec::new()), ..Self::default() }
    }

    /// Whether it has a picture of one of the catalog's `kinds`.
    pub(crate) fn has_picture(&self, kinds: &[String]) -> bool {
        kinds.iter().any(|kind| match kind.as_str() {
            "poster" => self.image_tags.as_ref().is_some_and(|tags| tags.contains_key("Primary")),
            "backdrop" => self.backdrop_image_tags.as_ref().is_some_and(|tags| !tags.is_empty()),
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

/// A user id in a path must be the token's profile's.
pub(crate) fn check_user(caller: &Caller, user: &str) -> JfResult<()> {
    if parse(user) == Some(caller.token.profile) { Ok(()) } else { Err(JfError::NotFound) }
}

/// Jellyfin reports the signed index even when the page skips no items.
pub(crate) fn reported_start(q: &Q) -> JfResult<i32> {
    match q.get("StartIndex").map(str::trim) {
        None | Some("") => Ok(0),
        Some(value) => value.parse().map_err(|_| JfError::Validation(&["startIndex"])),
    }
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
    q.check_item_filters(false)?;
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    if let Some(answer) = browse::live_items(&jellyfin, &caller, &q).await? {
        return Ok(answer);
    }
    if let Some(answer) = crate::lists::items(&jellyfin, &caller, &q).await? {
        return Ok(answer);
    }
    // Explicit movie lists bind a signed 32-bit index. Parent-only and mixed
    // requests still accept larger offsets.
    let movie_start = if q.get("StartIndex").is_some()
        && let [kind] = q.list("IncludeItemTypes").as_slice()
        && kind.eq_ignore_ascii_case("Movie")
    {
        Some(reported_start(&q)?)
    } else {
        None
    };
    let mut page = match crate::mixed::search(&jellyfin, &caller, &q).await? {
        Some(found) => found,
        None => found(&jellyfin, &caller, &q).await?,
    };
    if let Some(start) = movie_start {
        page.start_index = i64::from(start);
    }
    // Mixed searches still need full counts to allocate the page.
    if q.flag("EnableTotalRecordCount") == Some(false) {
        page.total_record_count = page.items.len();
    }
    Ok(Json(page).into_response())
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

/// Validate the path before looking up a token's media source. The
/// general id reader also accepts dashes in arbitrary positions.
pub(crate) fn item_id(jellyfin: &Jellyfin, caller: &Caller, id: &str) -> JfResult<Named> {
    let id = id.trim();
    let invalid = JfError::Validation(&["itemId"]);
    if !matches!(id.len(), 32 | 36) || Uuid::try_parse(id).is_err() {
        return Err(invalid);
    }
    jellyfin.item_named(caller.token.id, id).ok_or(invalid)
}

/// `/Items/{id}`: a movie or an episode with its media sources (by one of
/// theirs, as that version), a show, a season, a view, a person, Live TV's
/// channel, program or view, or a genre or studio.
async fn item(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>, q: Q) -> JfResult<Response> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let Named { id, copy } = item_id(&jellyfin, &caller, &id)?;
    if let Some(work) = named(&jellyfin, &caller, &[id]).await?.pop() {
        let work = Listed { version: copy, ..work };
        let item =
            build(&jellyfin, &caller, vec![work], Fields::all()).await?.into_iter().next().ok_or(JfError::NotFound)?;
        if item.media_sources.is_some() {
            crate::trickplay::opened(&jellyfin, &caller, id);
        }
        return Ok(Json(item).into_response());
    }
    Ok(Json(other_item(&jellyfin, &caller, id, true).await?).into_response())
}

/// The name and type for DisplayContent, with the same visibility as
/// requesting the item, without opening media sources or starting previews.
pub(crate) async fn display(jellyfin: &Jellyfin, caller: &Caller, id: Uuid) -> JfResult<(String, &'static str)> {
    if let Some(work) = named(jellyfin, caller, &[id]).await?.pop() {
        let kind = work.item_type().ok_or(JfError::NotFound)?;
        return Ok((work.title, kind));
    }
    match other_item(jellyfin, caller, id, false).await? {
        Listing::Work(item) => Ok((item.name, item.kind)),
        Listing::Live(item) => {
            let kind = item.kind();
            Ok((item.name, kind))
        }
    }
}

/// A visible list or any other item outside the catalog's works.
async fn other_item(jellyfin: &Jellyfin, caller: &Caller, id: Uuid, details: bool) -> JfResult<Listing> {
    if let Some(folder) = crate::lists::item(jellyfin, caller, id).await? {
        return Ok(Listing::work(folder));
    }
    non_list_item(jellyfin, caller, id, details).await
}

async fn non_list_item(jellyfin: &Jellyfin, caller: &Caller, id: Uuid, details: bool) -> JfResult<Listing> {
    if let Some(library) = libraries(jellyfin, caller).await?.iter().find(|l| l.id == id) {
        let view = if details {
            as_views(jellyfin, &[library]).await.pop().ok_or(JfError::MissingItem)?
        } else {
            libraries::view(jellyfin, library, None)
        };
        return Ok(Listing::work(view));
    }
    if let Some(person) = browse::person(jellyfin, caller, id).await? {
        return Ok(Listing::work(person));
    }
    if id == crate::live_tv::view_id(jellyfin) && crate::live_tv::has_live(jellyfin, caller).await? {
        return Ok(Listing::work(live_view(jellyfin).await));
    }
    // Live TV's trouble doesn't keep a genre or a studio from opening.
    let live = crate::live_tv::item(jellyfin, caller, id, details).await;
    if let Ok(Some(live)) = live {
        return Ok(Listing::Live(Box::new(live)));
    }
    if let Some(named) = browse::genre_or_studio(jellyfin, caller, id).await? {
        return Ok(Listing::work(named));
    }
    live?;
    Err(JfError::MissingItem)
}

/// `/Items/{id}/Ancestors`: what a work is in, the nearest first: an
/// episode's season and show, a season's show, then the first library in
/// the profile's order that holds it, else that holds its show. A list
/// belongs to the view named by its ParentId.
async fn ancestors(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<Vec<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let id = item_id(&jellyfin, &caller, &id)?.id;
    let (parent, show) = jellyfin.inner.catalog.parents(&[id]).await?.remove(&id).unwrap_or((id, id));
    // Itself first, for whether it's seen; a parent that's the show, once.
    let mut above = named(&jellyfin, &caller, &[id, parent, show]).await?;
    if above.first().is_none_or(|work| work.id != id) {
        if let Some(list) = crate::lists::item(&jellyfin, &caller, id).await? {
            if let Some(parent) = list.parent_id.as_deref().and_then(parse) {
                let view = crate::lists::item(&jellyfin, &caller, parent).await?.ok_or(JfError::MissingItem)?;
                return Ok(Json(vec![view]));
            }
        } else {
            non_list_item(&jellyfin, &caller, id, true).await?;
        }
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
    q.check_limit()?;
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
/// episode, as that episode. Asked for `Series` alone, the shows themselves
/// either way, as they're items to Jellyfin like any other. With `IsPlayed`,
/// only those played or not, looked for as far back as it takes.
async fn latest(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<Vec<Item>>> {
    q.check_item_filters(true)?;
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
    let marked = played.map(|watched| MarkedBy { profile: caller.token.profile, watched });
    let shows_alone = kinds.is_some_and(|kinds| wants(Some(kinds), "show") && !wants(Some(kinds), "episode"));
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
            found.extend(latest_works(&jellyfin, &caller, library.id, "movie", marked).await?);
            continue;
        }
        if shows_alone {
            found.extend(latest_works(&jellyfin, &caller, library.id, "show", marked).await?);
            continue;
        }
        if !wants(kinds, "episode") && !wants(kinds, "show") {
            continue;
        }
        let of = EpisodesOf::Library(library.id);
        let rows = catalog.episodes(access, of, true, marked, Some(LATEST_EPISODES_READ)).await?;
        let episodes = shows::fold(rows);
        let ids: Vec<Uuid> = episodes.iter().map(|e| e.row.id).collect();
        let data = match played {
            Some(_) => catalog.people_data(caller.token.profile, &ids).await?,
            None => HashMap::new(),
        };
        for episode in episodes {
            // A double file goes by its first.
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

/// The movies or shows (`kind`) of a library for [`latest`], the latest to
/// arrive first, each with when it did.
async fn latest_works(
    jellyfin: &Jellyfin,
    caller: &Caller,
    library: Uuid,
    kind: &str,
    marked: Option<MarkedBy>,
) -> JfResult<Vec<(i64, Listed)>> {
    let catalog = &jellyfin.inner.catalog;
    let access = &caller.limits.access;
    // Whether a show is watched is its episodes', which the catalog doesn't
    // read here: every show is looked through.
    let through = kind == "show" && marked.is_some();
    let most = if through { WALK_AT_MOST } else { LATEST_AT_MOST };
    let found = catalog.recent_arrivals(access, library, marked, u32::try_from(most).unwrap_or(u32::MAX)).await?;
    let added: HashMap<Uuid, i64> = found.iter().map(|w| (w.work.id, w.added)).collect();
    let mut works: Vec<Listed> =
        found.into_iter().map(|w| w.work).filter(|w| w.kind == kind).map(|w| Listed::of(w, Some(library))).collect();
    if kind == "show" {
        let played = marked.map(|m| m.watched);
        Traits { played, ..Traits::default() }.keep(jellyfin, caller, &mut works).await?;
    }
    works.truncate(LATEST_AT_MOST);
    Ok(works.into_iter().filter_map(|w| Some((*added.get(&w.id)?, w))).collect())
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

/// Unlike a UserData request, browsing always uses the token's profile.
async fn visible_item(jellyfin: &Jellyfin, caller: &Caller, path: &crate::watched::ItemPath, q: &Q) -> JfResult<Uuid> {
    for user in [path.user.as_deref(), q.get("userId")].into_iter().flatten() {
        check_user(caller, user)?;
    }
    let id = item_id(jellyfin, caller, &path.id)?.id;
    display(jellyfin, caller, id).await?;
    Ok(id)
}

async fn empty_array(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<crate::watched::ItemPath>,
    q: Q,
) -> JfResult<Json<[(); 0]>> {
    visible_item(&jellyfin, &caller, &path, &q).await?;
    Ok(Json([]))
}

async fn intros(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<crate::watched::ItemPath>,
    q: Q,
) -> JfResult<Json<QueryResult<()>>> {
    visible_item(&jellyfin, &caller, &path, &q).await?;
    Ok(Json(QueryResult::all(Vec::new())))
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ThemeResult {
    owner_id: String,
    #[serde(flatten)]
    page: QueryResult<()>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ThemeMedia {
    theme_videos_result: ThemeResult,
    theme_songs_result: ThemeResult,
    soundtrack_songs_result: ThemeResult,
}

async fn theme_media(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<crate::watched::ItemPath>,
    q: Q,
) -> JfResult<Json<ThemeMedia>> {
    let id = visible_item(&jellyfin, &caller, &path, &q).await?;
    let empty = |owner| ThemeResult { owner_id: hex(owner), page: QueryResult::all(Vec::new()) };
    Ok(Json(ThemeMedia {
        theme_videos_result: empty(id),
        theme_songs_result: empty(id),
        soundtrack_songs_result: empty(Uuid::nil()),
    }))
}
