//! Browsing (jellyfin.md#what-maps-to-what): the profile's movie libraries
//! as views, their movies, a movie with its media sources and the
//! profile's watch state, Continue Watching, and pictures.
//!
//! So far, movie libraries only: shows, music and the rest of `/Items`'
//! filters and sorts come with phase 1c. Listings are read through the
//! catalog's keyset pages and paged by `StartIndex` and `Limit` over them.

use std::collections::{BTreeMap, HashMap};

use axum::body::Body as HttpBody;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use catalog::{CopyToPlay, Library, PeopleData, WorkSummary};
use serde::Serialize;
use transcoder_api::{DynamicRange, MediaInfo, MediaStream, StreamKind};
use uuid::Uuid;

use crate::client::Q;
use crate::ids::{hex, parse};
use crate::users::iso;
use crate::{Caller, Jellyfin, JfError, JfResult, MaybeCaller};

/// Jellyfin counts time in ticks of 100 nanoseconds.
pub(crate) const TICKS_PER_MS: i64 = 10_000;
/// A catalog page read while walking a library.
const PAGE: u32 = 200;
/// The most works a listing walks through.
const WALK_AT_MOST: usize = 100_000;
/// The most items one answer lists.
const LIMIT_AT_MOST: usize = 2000;
/// Continue Watching's length.
const RESUME_AT_MOST: u32 = 50;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userviews", get(views))
        .route("/users/{user}/views", get(user_views))
        .route("/items", get(items))
        .route("/users/{user}/items", get(user_items))
        .route("/items/{id}", get(item))
        .route("/users/{user}/items/{id}", get(user_item))
        .route("/useritems/resume", get(resume))
        .route("/users/{user}/items/resume", get(user_resume))
        .route("/items/latest", get(latest))
        .route("/users/{user}/items/latest", get(user_latest))
        .route("/shows/nextup", get(empty_list))
        .route("/items/{id}/similar", get(empty_list))
        .route("/items/{id}/specialfeatures", get(empty_array))
        .route("/users/{user}/items/{id}/specialfeatures", get(empty_array))
        .route("/items/{id}/localtrailers", get(empty_array))
        .route("/users/{user}/items/{id}/localtrailers", get(empty_array))
        .route("/items/{id}/thememedia", get(empty_array))
        .route("/items/{id}/images/{kind}", get(image).head(image))
        .route("/items/{id}/images/{kind}/{index}", get(image_at).head(image_at))
}

/// Jellyfin's list answer.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct QueryResult<T> {
    items: Vec<T>,
    total_record_count: usize,
    start_index: usize,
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
    can_delete: bool,
    can_download: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    sort_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_ids: Option<BTreeMap<&'static str, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_time_ticks: Option<i64>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    user_data: Option<UserData>,
    image_tags: BTreeMap<&'static str, String>,
    backdrop_image_tags: Vec<String>,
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
}

/// A copy of a work as a media source.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct MediaSource {
    pub(crate) protocol: &'static str,
    pub(crate) id: String,
    pub(crate) path: String,
    #[serde(rename = "Type")]
    pub(crate) kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) container: Option<String>,
    pub(crate) size: i64,
    pub(crate) name: String,
    pub(crate) is_remote: bool,
    pub(crate) e_tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) run_time_ticks: Option<i64>,
    pub(crate) read_at_native_framerate: bool,
    pub(crate) ignore_dts: bool,
    pub(crate) ignore_index: bool,
    pub(crate) gen_pts_input: bool,
    pub(crate) supports_transcoding: bool,
    pub(crate) supports_direct_stream: bool,
    pub(crate) supports_direct_play: bool,
    pub(crate) is_infinite_stream: bool,
    pub(crate) requires_opening: bool,
    pub(crate) requires_closing: bool,
    pub(crate) requires_looping: bool,
    pub(crate) supports_probing: bool,
    pub(crate) video_type: &'static str,
    pub(crate) media_streams: Vec<Stream>,
    pub(crate) media_attachments: [(); 0],
    pub(crate) formats: [(); 0],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) bitrate: Option<i64>,
    pub(crate) required_http_headers: BTreeMap<String, String>,
    pub(crate) transcoding_sub_protocol: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) transcoding_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) transcoding_container: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) default_audio_stream_index: Option<i64>,
}

/// A track of a media source.
#[derive(Serialize, Debug, Clone)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Stream {
    #[serde(rename = "Type")]
    kind: &'static str,
    index: i64,
    codec: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    display_title: String,
    is_default: bool,
    is_forced: bool,
    is_hearing_impaired: bool,
    is_interlaced: bool,
    is_external: bool,
    is_text_subtitle_stream: bool,
    supports_external_stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    level: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bit_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bit_depth: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    real_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    average_frame_rate: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pixel_format: Option<String>,
    video_range: &'static str,
    video_range_type: &'static str,
    audio_spatial_format: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sample_rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delivery_method: Option<&'static str>,
}

/// The views: the movie libraries, as Jellyfin's `CollectionFolder`s.
/// Shows, music and videos come with phase 1c.
async fn movie_libraries(jellyfin: &Jellyfin, caller: &Caller) -> JfResult<Vec<Library>> {
    let seen = jellyfin.inner.catalog.libraries_seen(&caller.limits.access).await?;
    Ok(seen.into_iter().filter(|l| l.kind == "movies").collect())
}

fn view(jellyfin: &Jellyfin, library: &Library) -> Item {
    Item {
        name: library.name.clone(),
        server_id: jellyfin.server_id(),
        id: hex(library.id),
        etag: Some(hex(library.id)),
        sort_name: Some(library.name.to_lowercase()),
        is_folder: true,
        kind: "CollectionFolder",
        collection_type: Some("movies"),
        media_type: "Unknown",
        location_type: Some("FileSystem"),
        play_access: Some("Full"),
        ..Item::default()
    }
}

/// A user id in a path must be the token's profile's.
pub(crate) fn check_user(caller: &Caller, user: &str) -> JfResult<()> {
    if parse(user) == Some(caller.token.profile) { Ok(()) } else { Err(JfError::NotFound) }
}

/// `/UserViews`: the profile's libraries.
async fn views(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let items: Vec<Item> = movie_libraries(&jellyfin, &caller).await?.iter().map(|l| view(&jellyfin, l)).collect();
    Ok(Json(QueryResult { total_record_count: items.len(), items, start_index: 0 }))
}

async fn user_views(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    check_user(&caller, &user)?;
    views(State(jellyfin), caller, q).await
}

/// A work as a listing has it.
#[derive(Debug, Clone)]
struct Listed {
    id: Uuid,
    kind: String,
    title: String,
    sort_title: String,
    year: Option<i64>,
    library: Option<Uuid>,
}

impl Listed {
    fn of(summary: WorkSummary, library: Uuid) -> Self {
        Self {
            id: summary.id,
            kind: summary.kind,
            title: summary.title,
            sort_title: summary.sort_title,
            year: summary.year,
            library: Some(library),
        }
    }
}

/// The top-level works of `library`, by sort title, walking the
/// catalog's pages until there are `at_least` (all of them for
/// `usize::MAX`, up to [`WALK_AT_MOST`]); and how many it has, up to
/// that too.
async fn walk(
    jellyfin: &Jellyfin,
    caller: &Caller,
    library: Uuid,
    at_least: usize,
    into: &mut Vec<Listed>,
) -> JfResult<usize> {
    let mut after = None;
    let mut total = None;
    let before = into.len();
    loop {
        let page = jellyfin.inner.catalog.library_works(&caller.limits.access, library, after, PAGE, false).await?;
        let total = *total.get_or_insert_with(|| usize::try_from(page.total).unwrap_or(0).min(WALK_AT_MOST));
        into.extend(page.items.into_iter().map(|w| Listed::of(w, library)));
        match page.next {
            Some(next) if into.len() - before < at_least.min(WALK_AT_MOST) => after = Some(next),
            _ => return Ok(total),
        }
    }
}

/// `/Items`: the movies of a library (`ParentId`), of every movie library
/// (`Recursive` or `IncludeItemTypes=Movie`), or those named (`Ids`); the
/// views without any of them. With `Filters` (`IsResumable`, `IsPlayed`,
/// `IsUnplayed`, `IsFavorite`), `IsPlayed`, `SearchTerm`, `SortBy`
/// (`SortName`, `ProductionYear`, `DatePlayed`), `SortOrder`, `StartIndex`
/// and `Limit`.
async fn items(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let types: Vec<String> = q.list("IncludeItemTypes").iter().map(|t| t.to_ascii_lowercase()).collect();
    let wants_movies = types.is_empty() || types.iter().any(|t| t == "movie");
    let libraries = movie_libraries(&jellyfin, &caller).await?;
    let ids: Vec<Uuid> = q.list("Ids").iter().filter_map(|id| parse(id)).collect();
    let mut works: Vec<Listed> = Vec::new();
    if !q.list("Ids").is_empty() {
        for id in ids.into_iter().take(LIMIT_AT_MOST) {
            if let Some(work) = jellyfin.inner.catalog.work_to_play(&caller.limits.access, id).await? {
                works.push(Listed {
                    id: work.id,
                    sort_title: catalog::sort_title(&work.title),
                    kind: work.kind,
                    title: work.title,
                    year: work.year,
                    library: None,
                });
            }
        }
    } else if let Some(parent) = q.get("ParentId") {
        let parent = parse(parent).ok_or(JfError::NotFound)?;
        if let Some(library) = libraries.iter().find(|l| l.id == parent)
            && wants_movies
        {
            // A library's movies by name, as it pages them, are read only
            // as far as the page asked for.
            let plain = ["SearchTerm", "NameStartsWith", "Filters", "IsPlayed", "IsFavorite"]
                .iter()
                .all(|name| q.get(name).is_none())
                && q.list("SortBy").iter().all(|s| s.eq_ignore_ascii_case("SortName"))
                && !q.get("SortOrder").is_some_and(|o| o.to_ascii_lowercase().starts_with("desc"))
                && types.iter().all(|t| t == "movie");
            if plain {
                let start = usize::try_from(q.number("StartIndex").unwrap_or(0)).unwrap_or(0);
                let limit = page_limit(&q);
                let total = walk(&jellyfin, &caller, library.id, start.saturating_add(limit), &mut works).await?;
                // Movies alone, the library's count is theirs; otherwise
                // the library is walked and counted below.
                if works.iter().all(|w| w.kind == "movie") {
                    let page: Vec<Listed> = works.into_iter().skip(start).take(limit).collect();
                    let with_sources = q.list("Fields").iter().any(|f| f.eq_ignore_ascii_case("MediaSources"));
                    let items = build(&jellyfin, &caller, page, with_sources).await?;
                    return Ok(Json(QueryResult { items, total_record_count: total, start_index: start.min(total) }));
                }
                works.clear();
            }
            walk(&jellyfin, &caller, library.id, usize::MAX, &mut works).await?;
        }
    } else if q.flag("Recursive") == Some(true) || !types.is_empty() {
        if wants_movies {
            for library in &libraries {
                walk(&jellyfin, &caller, library.id, usize::MAX, &mut works).await?;
            }
            let mut seen = std::collections::HashSet::new();
            works.retain(|w| seen.insert(w.id));
        }
    } else {
        let items: Vec<Item> = libraries.iter().map(|l| view(&jellyfin, l)).collect();
        return Ok(Json(QueryResult { total_record_count: items.len(), items, start_index: 0 }));
    }
    works.retain(|w| w.kind == "movie");
    if let Some(term) = q.get("SearchTerm").map(str::to_lowercase) {
        works.retain(|w| w.title.to_lowercase().contains(&term));
    }
    // By the sort name, as Jellyfin does: "The Matrix" is under M.
    if let Some(start) = q.get("NameStartsWith").map(catalog::sort_title) {
        works.retain(|w| w.sort_title.starts_with(&start));
    }
    let filters: Vec<String> = q.list("Filters").iter().map(|f| f.to_ascii_lowercase()).collect();
    let played = q.flag("IsPlayed").or_else(|| {
        if filters.iter().any(|f| f == "isplayed") {
            Some(true)
        } else if filters.iter().any(|f| f == "isunplayed") {
            Some(false)
        } else {
            None
        }
    });
    let sorts: Vec<String> = q.list("SortBy").iter().map(|s| s.to_ascii_lowercase()).collect();
    let needs_data = played.is_some()
        || filters.iter().any(|f| f == "isresumable")
        || sorts.iter().any(|s| s == "dateplayed" || s == "datelastcontentadded");
    let all_ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
    let data = if needs_data {
        jellyfin.inner.catalog.people_data(caller.token.profile, &all_ids).await?
    } else {
        HashMap::new()
    };
    if filters.iter().any(|f| f == "isfavorite" || f == "likes") || q.flag("IsFavorite") == Some(true) {
        // My List comes with phase 1c.
        works.clear();
    }
    if filters.iter().any(|f| f == "isresumable") {
        // As Continue Watching has it: not a work taken off it.
        works.retain(|w| data.get(&w.id).is_some_and(|d| d.resume.is_some() && !d.hidden));
    }
    if let Some(played) = played {
        works.retain(|w| data.get(&w.id).is_some_and(|d| d.watched) == played);
    }
    // By name, whatever else: libraries are walked one after another, and
    // a sort this API doesn't know is by name.
    works.sort_by(|a, b| a.sort_title.cmp(&b.sort_title).then(a.id.cmp(&b.id)));
    match sorts.first().map(String::as_str) {
        Some("productionyear" | "premieredate") => works.sort_by_key(|a| a.year),
        Some("dateplayed") => works.sort_by_key(|w| data.get(&w.id).and_then(|d| d.last_watched)),
        _ => {}
    }
    if q.get("SortOrder").is_some_and(|o| o.to_ascii_lowercase().starts_with("desc")) {
        works.reverse();
    }
    let total = works.len();
    let start = usize::try_from(q.number("StartIndex").unwrap_or(0)).unwrap_or(0).min(total);
    let limit = page_limit(&q);
    let page: Vec<Listed> = works.into_iter().skip(start).take(limit).collect();
    let with_sources = q.list("Fields").iter().any(|f| f.eq_ignore_ascii_case("MediaSources"));
    let items = build(&jellyfin, &caller, page, with_sources).await?;
    Ok(Json(QueryResult { items, total_record_count: total, start_index: start }))
}

/// The most items a page asks for, up to [`LIMIT_AT_MOST`].
fn page_limit(q: &Q) -> usize {
    q.number("Limit").and_then(|n| usize::try_from(n).ok()).unwrap_or(LIMIT_AT_MOST).min(LIMIT_AT_MOST)
}

async fn user_items(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(user): Path<String>,
    q: Q,
) -> JfResult<Json<QueryResult<Item>>> {
    check_user(&caller, &user)?;
    items(State(jellyfin), caller, q).await
}

/// `/Items/{id}`: a movie, with its media sources; or a view.
async fn item(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>, q: Q) -> JfResult<Json<Item>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let id = parse(&id).ok_or(JfError::NotFound)?;
    if let Some(library) = movie_libraries(&jellyfin, &caller).await?.iter().find(|l| l.id == id) {
        return Ok(Json(view(&jellyfin, library)));
    }
    let work = jellyfin.inner.catalog.work_to_play(&caller.limits.access, id).await?.ok_or(JfError::NotFound)?;
    if work.kind != "movie" {
        return Err(JfError::NotFound);
    }
    let listed = Listed {
        id: work.id,
        sort_title: catalog::sort_title(&work.title),
        kind: work.kind,
        title: work.title,
        year: work.year,
        library: None,
    };
    build(&jellyfin, &caller, vec![listed], true).await?.into_iter().next().map(Json).ok_or(JfError::NotFound)
}

async fn user_item(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
    q: Q,
) -> JfResult<Json<Item>> {
    check_user(&caller, &user)?;
    item(State(jellyfin), caller, Path(id), q).await
}

/// `/UserItems/Resume`: Continue Watching, the latest first.
async fn resume(State(jellyfin): State<Jellyfin>, caller: Caller, q: Q) -> JfResult<Json<QueryResult<Item>>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    let types: Vec<String> = q.list("IncludeItemTypes").iter().map(|t| t.to_ascii_lowercase()).collect();
    if !types.is_empty() && !types.iter().any(|t| t == "movie") {
        return Ok(Json(QueryResult { items: Vec::new(), total_record_count: 0, start_index: 0 }));
    }
    let access = &caller.limits.access;
    let ids = jellyfin.inner.catalog.resumable(access, caller.token.profile, RESUME_AT_MOST).await?;
    let mut works = Vec::new();
    for id in ids {
        if let Some(work) = jellyfin.inner.catalog.work_to_play(access, id).await?
            && work.kind == "movie"
        {
            works.push(Listed {
                id: work.id,
                sort_title: catalog::sort_title(&work.title),
                kind: work.kind,
                title: work.title,
                year: work.year,
                library: None,
            });
        }
    }
    let limit = q.number("Limit").and_then(|n| usize::try_from(n).ok()).unwrap_or(works.len());
    works.truncate(limit);
    let with_sources = q.list("Fields").iter().any(|f| f.eq_ignore_ascii_case("MediaSources"));
    let items = build(&jellyfin, &caller, works, with_sources).await?;
    Ok(Json(QueryResult { total_record_count: items.len(), items, start_index: 0 }))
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

/// `/Items/Latest`: none yet. Recently added comes with the home rows.
async fn latest(_caller: Caller) -> Json<[(); 0]> {
    Json([])
}

async fn user_latest(caller: Caller, Path(user): Path<String>) -> JfResult<Json<[(); 0]>> {
    check_user(&caller, &user)?;
    Ok(Json([]))
}

async fn empty_list(_caller: Caller) -> Json<QueryResult<()>> {
    Json(QueryResult { items: Vec::new(), total_record_count: 0, start_index: 0 })
}

async fn empty_array(_caller: Caller) -> Json<[(); 0]> {
    Json([])
}

/// Items for `works`, as apps read them: with their watch state, pictures,
/// and with `with_sources` their media sources, which are made for the
/// caller's sign-in.
async fn build(jellyfin: &Jellyfin, caller: &Caller, works: Vec<Listed>, with_sources: bool) -> JfResult<Vec<Item>> {
    let catalog = &jellyfin.inner.catalog;
    let ids: Vec<Uuid> = works.iter().map(|w| w.id).collect();
    let facts = catalog.work_facts(&ids).await?;
    let posters = catalog.chosen_pictures(&ids, "poster").await?;
    let backdrops = catalog.chosen_pictures(&ids, "backdrop").await?;
    let data = catalog.people_data(caller.token.profile, &ids).await?;
    let durations = catalog.durations(&ids).await?;
    let mut items = Vec::with_capacity(works.len());
    for work in works {
        let id = hex(work.id);
        let duration = durations.get(&work.id).copied();
        let facts = facts.get(&work.id);
        let mut image_tags = BTreeMap::new();
        let poster = posters.get(&work.id);
        if let Some(poster) = poster {
            image_tags.insert("Primary", tag(&poster.hash));
        }
        let mut item = Item {
            name: work.title.clone(),
            server_id: jellyfin.server_id(),
            id: id.clone(),
            etag: None,
            can_delete: false,
            can_download: caller.limits.playing.downloads,
            sort_name: Some(work.sort_title.clone()),
            original_title: facts.and_then(|f| f.original_title.clone()).filter(|t| *t != work.title),
            production_year: work.year,
            overview: facts.and_then(|f| f.summary.clone()),
            provider_ids: facts.map(|f| provider_ids(&f.ids)),
            run_time_ticks: duration.map(|d| d * TICKS_PER_MS),
            is_folder: false,
            parent_id: work.library.map(hex),
            kind: "Movie",
            collection_type: None,
            media_type: "Video",
            location_type: Some("FileSystem"),
            video_type: Some("VideoFile"),
            play_access: Some("Full"),
            user_data: Some(user_data(&id, data.get(&work.id), duration)),
            image_tags,
            backdrop_image_tags: backdrops.get(&work.id).map(|b| tag(&b.hash)).into_iter().collect(),
            primary_image_aspect_ratio: poster.and_then(|p| match (p.width, p.height) {
                (Some(w), Some(h)) if h > 0 => Some(w as f64 / h as f64),
                _ => None,
            }),
            ..Item::default()
        };
        if with_sources && let Some(full) = catalog.work_to_play(&caller.limits.access, work.id).await? {
            let sources: Vec<MediaSource> =
                full.copies.iter().map(|copy| media_source(jellyfin, caller, &full.title, work.id, copy)).collect();
            if let Some(first) = sources.first() {
                item.path = Some(first.path.clone());
                item.container = first.container.clone();
                item.media_streams = Some(first.media_streams.clone());
            }
            item.media_sources = Some(sources);
        }
        items.push(item);
    }
    Ok(items)
}

/// A picture's tag: what changes when the picture does.
pub(crate) fn tag(hash: &str) -> String {
    hash.chars().take(32).collect()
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
        last_played_date: data.and_then(|d| d.last_watched.or(resume.map(|r| r.updated))).map(iso),
        played_percentage: length
            .filter(|_| position > 0)
            .map(|d| (position as f64 / d as f64 * 100.0).clamp(0.0, 100.0)),
    }
}

/// Jellyfin's container names.
fn container_name(container: &str) -> String {
    match container {
        c if c.starts_with("matroska") => "mkv".into(),
        c if c.starts_with("mov,mp4") || c == "mov" => "mp4".into(),
        "mpegts" => "ts".into(),
        c => c.split(',').next().unwrap_or(c).to_owned(),
    }
}

/// A copy as a media source, its id made for the caller's sign-in. Played
/// as it is unless `PlaybackInfo` decides otherwise; a copy of several
/// parts never is, as an app plays one file: its stream joins them
/// (jellyfin.md#playing). Its path is the first file's name alone, never
/// where it is.
pub(crate) fn media_source(
    jellyfin: &Jellyfin,
    caller: &Caller,
    title: &str,
    work: Uuid,
    copy: &CopyToPlay,
) -> MediaSource {
    let id = jellyfin.inner.keys.media_source(caller.token.id, copy.id);
    jellyfin.plays().source_given(&id, caller.token.id, work, copy.id);
    let part = copy.parts.first();
    let info: Option<MediaInfo> = part.and_then(|p| p.probe.as_deref()).and_then(|p| serde_json::from_str(p).ok());
    let streams = info.as_ref().map(|i| i.streams.iter().map(stream).collect()).unwrap_or_default();
    let file_name = part.and_then(|p| p.path.rsplit('/').next()).unwrap_or(title).to_owned();
    let stem = file_name.rsplit_once('.').map_or(file_name.as_str(), |(stem, _)| stem).to_owned();
    let one_file = copy.parts.len() <= 1;
    MediaSource {
        protocol: "File",
        id,
        path: format!("/{file_name}"),
        kind: "Default",
        container: part.and_then(|p| p.container.as_deref()).map(container_name),
        size: copy.parts.iter().map(|p| p.size).sum(),
        name: copy.edition.clone().unwrap_or(stem),
        is_remote: false,
        e_tag: hex(copy.id),
        run_time_ticks: copy.duration.map(|d| d * TICKS_PER_MS),
        read_at_native_framerate: false,
        ignore_dts: false,
        ignore_index: false,
        gen_pts_input: false,
        supports_transcoding: true,
        supports_direct_stream: one_file,
        supports_direct_play: one_file,
        is_infinite_stream: false,
        requires_opening: false,
        requires_closing: false,
        requires_looping: false,
        supports_probing: true,
        video_type: "VideoFile",
        media_streams: streams,
        media_attachments: [],
        formats: [],
        bitrate: info.as_ref().and_then(|i| i.bitrate),
        required_http_headers: BTreeMap::new(),
        transcoding_sub_protocol: "http",
        transcoding_url: None,
        transcoding_container: None,
        default_audio_stream_index: info.as_ref().and_then(|i| i.default_audio()).map(|s| s.index),
    }
}

/// Jellyfin's codec names: FFprobe's, but a few.
fn codec_name(codec: &str) -> String {
    match codec {
        "subrip" => "srt".into(),
        "hdmv_pgs_subtitle" => "pgssub".into(),
        "dvd_subtitle" => "dvdsub".into(),
        "dvb_subtitle" => "dvbsub".into(),
        c => c.to_ascii_lowercase(),
    }
}

/// Jellyfin's name for a video's dynamic range (`VideoRangeType`).
pub(crate) fn range_type(s: &MediaStream) -> &'static str {
    let plus = s.hdr10plus == Some(true);
    match s.dynamic_range.unwrap_or_default() {
        DynamicRange::Sdr => "SDR",
        DynamicRange::Hdr10 => "HDR10",
        DynamicRange::Hdr10plus => "HDR10Plus",
        DynamicRange::Hlg => "HLG",
        DynamicRange::DolbyVision => match (s.dv_profile, s.dv_bl_compat) {
            (Some(7), _) if plus => "DOVIWithELHDR10Plus",
            (Some(7), _) => "DOVIWithEL",
            (_, Some(1 | 6)) if plus => "DOVIWithHDR10Plus",
            (_, Some(1 | 6)) => "DOVIWithHDR10",
            (_, Some(2)) => "DOVIWithSDR",
            (_, Some(4)) => "DOVIWithHLG",
            _ => "DOVI",
        },
    }
}

pub(crate) fn stream_title(s: &MediaStream) -> String {
    let mut parts: Vec<String> = Vec::new();
    match s.kind {
        StreamKind::Video => {
            if let Some(height) = s.height {
                parts.push(match height {
                    h if h >= 2000 => "4K".into(),
                    h if h >= 1000 => "1080p".into(),
                    h if h >= 700 => "720p".into(),
                    h => format!("{h}p"),
                });
            }
            parts.push(codec_name(&s.codec).to_uppercase());
            if s.dynamic_range.is_some_and(DynamicRange::is_hdr) {
                parts.push(range_type(s).to_owned());
            }
        }
        StreamKind::Audio | StreamKind::Subtitle => {
            parts.push(s.language.clone().unwrap_or_else(|| "Unknown".into()));
            parts.push(codec_name(&s.codec).to_uppercase());
            match (s.kind, s.channels) {
                (StreamKind::Audio, Some(1)) => parts.push("Mono".into()),
                (StreamKind::Audio, Some(2)) => parts.push("Stereo".into()),
                (StreamKind::Audio, Some(6)) => parts.push("5.1".into()),
                (StreamKind::Audio, Some(8)) => parts.push("7.1".into()),
                (StreamKind::Audio, Some(n)) => parts.push(format!("{n} ch")),
                _ => {}
            }
            if s.forced {
                parts.push("Forced".into());
            }
        }
    }
    let base = parts.join(" - ");
    match &s.title {
        Some(title) if !title.trim().is_empty() && s.kind != StreamKind::Video => format!("{title} - {base}"),
        _ => base,
    }
}

fn stream(s: &MediaStream) -> Stream {
    let text = s.kind == StreamKind::Subtitle
        && s.text_based.unwrap_or(matches!(s.codec.as_str(), "subrip" | "ass" | "ssa" | "webvtt" | "mov_text"));
    let video = s.kind == StreamKind::Video;
    let hdr = s.dynamic_range.is_some_and(DynamicRange::is_hdr);
    Stream {
        kind: match s.kind {
            StreamKind::Video => "Video",
            StreamKind::Audio => "Audio",
            StreamKind::Subtitle => "Subtitle",
        },
        index: s.index,
        codec: codec_name(&s.codec),
        language: s.language.clone(),
        title: s.title.clone(),
        display_title: stream_title(s),
        is_default: s.default,
        is_forced: s.forced,
        is_hearing_impaired: s.title.as_deref().is_some_and(|t| {
            let t = t.to_lowercase();
            t.contains("sdh") || t.contains("hearing")
        }),
        is_interlaced: s.interlaced.unwrap_or(false),
        is_external: false,
        is_text_subtitle_stream: text,
        // Subtitles as files of their own come with phase 1c: until then
        // they play from the file.
        supports_external_stream: false,
        profile: s.profile.clone(),
        level: s.level.map(|l| l as f64),
        width: s.width,
        height: s.height,
        bit_rate: s.bitrate,
        bit_depth: s.bit_depth,
        real_frame_rate: s.frame_rate,
        average_frame_rate: s.frame_rate,
        pixel_format: s.pix_fmt.clone(),
        video_range: match (video, hdr) {
            (false, _) => "Unknown",
            (true, true) => "HDR",
            (true, false) => "SDR",
        },
        video_range_type: if video { range_type(s) } else { "Unknown" },
        audio_spatial_format: "None",
        channels: s.channels,
        channel_layout: s.channel_layout.clone(),
        sample_rate: s.sample_rate,
        delivery_method: (s.kind == StreamKind::Subtitle).then_some("Embed"),
    }
}

/// The picture kinds apps ask for, as the catalog names them.
fn picture_kind(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "primary" => "poster",
        "backdrop" => "backdrop",
        "logo" => "logo",
        "thumb" => "thumb",
        "banner" => "banner",
        "disc" => "disc",
        _ => return None,
    })
}

/// `/Items/{id}/Images/{kind}`: a work's chosen picture, as it was fetched
/// (resizing to the size asked for comes later). Apps load pictures
/// without a token, as Jellyfin lets them: a work's id opens its pictures
/// and nothing else. With a token, as some apps send, a work its profile
/// doesn't see has no pictures.
async fn image(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    Path((id, kind)): Path<(String, String)>,
) -> JfResult<Response> {
    picture(&jellyfin, caller, &id, &kind).await
}

async fn image_at(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    Path((id, kind, index)): Path<(String, String, String)>,
) -> JfResult<Response> {
    if index != "0" {
        return Err(JfError::NotFound);
    }
    picture(&jellyfin, caller, &id, &kind).await
}

async fn picture(jellyfin: &Jellyfin, caller: MaybeCaller, id: &str, kind: &str) -> JfResult<Response> {
    let (Some(work), Some(kind)) = (parse(id), picture_kind(kind)) else { return Err(JfError::NotFound) };
    let Some(blobs) = &jellyfin.inner.blobs else { return Err(JfError::NotFound) };
    if let Some(caller) = caller.0
        && !jellyfin.inner.catalog.sees(&caller.limits.access, work).await?
    {
        return Err(JfError::NotFound);
    }
    let picture = jellyfin.inner.catalog.chosen_picture(work, kind).await?.ok_or(JfError::NotFound)?;
    let bytes = match blobs.read(&picture.hash).await {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Err(JfError::NotFound),
        Err(err) => {
            tracing::error!(%work, "can't read a picture from the blob store: {err}");
            return Err(JfError::Internal);
        }
    };
    // Only what its own bytes say it is.
    let format = metadata::picture::Format::of(&bytes).ok_or(JfError::NotFound)?;
    let mut response = HttpBody::from(bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(format.content_type()));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    if let Ok(etag) = HeaderValue::from_str(&format!("\"{}\"", picture.hash)) {
        headers.insert(header::ETAG, etag);
    }
    Ok(response)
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
        };
        let read = user_data("ab", Some(&data), None);
        assert_eq!(read.playback_position_ticks, 6_000_000_000);
        assert_eq!(read.played_percentage, Some(10.0));
        assert!(!read.played);
        let none = user_data("ab", None, Some(1000));
        assert_eq!(none.playback_position_ticks, 0);
        assert_eq!(none.played_percentage, None);
    }

    #[test]
    fn containers_and_codecs_take_jellyfins_names() {
        assert_eq!(container_name("matroska,webm"), "mkv");
        assert_eq!(container_name("mov,mp4,m4a"), "mp4");
        assert_eq!(container_name("mp4"), "mp4");
        assert_eq!(codec_name("subrip"), "srt");
        assert_eq!(codec_name("HEVC"), "hevc");
    }
}
