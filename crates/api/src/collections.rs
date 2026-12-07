//! Collections and the rows they're pinned on
//! (catalog.md#collections-and-playlists, catalog.md#pinned-rows): a
//! library's collections, as a profile sees them, and for administrators
//! making, changing, ordering and deleting them; smart rules checked as
//! they're saved, with the editor's preview count (catalog.md#smart-rules).
//!
//! A collection is its library's: a profile sees it only where it sees the
//! library, holding only the works its limits let through, and one left
//! with nothing for it isn't there for it (unless its rule is about the
//! person looking). How one is made (its rule, its source, the tool that
//! keeps it) is for administrators alone.

use std::collections::HashMap;

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{
    Access, CatalogError, Collection, CollectionChange, CollectionOrder, CollectionPlace, CollectionsAfter, MoveTo,
    NewCollection, RowPlace, RulePlace, SmartRule, SortKey, WorksAfter,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::artwork::PictureInfo;
use crate::error::{ApiError, ErrorCode};
use crate::language::Lang;
use crate::libraries::{WorkInfo, cards, manager};
use crate::paging;
use crate::pictures::cover_info;
use crate::works::internal;
use crate::{AppState, Viewer};

/// Where a page of a collection's or a playlist's works ends, as `next`
/// keeps it, with the order it's a place in: after a work by what it's
/// sorted by, after a place in a shuffle, after a manual collection's work
/// by its keys and place, or after a playlist's entry by its place.
#[derive(Serialize, Deserialize)]
pub(crate) enum ListPlace {
    #[serde(rename = "s")]
    Sorted(String, SortKey, String),
    #[serde(rename = "r")]
    Shuffled(String, u32),
    #[serde(rename = "f")]
    Fixed(String, Vec<SortKey>, u64),
    #[serde(rename = "e")]
    Entry(u64),
}

impl ListPlace {
    /// A rule's place, in `order`, as `next` keeps it, with its id.
    pub(crate) fn of_rule(place: RulePlace, order: &str) -> (Uuid, Self) {
        match place {
            RulePlace::Sorted(after) => (after.id, Self::Sorted(order.to_owned(), after.key, after.sort_title)),
            RulePlace::Shuffled { at, id } => (id, Self::Shuffled(order.to_owned(), at)),
        }
    }

    /// The rule's place this is, in `order`; `None` if it isn't one there.
    pub(crate) fn rule(self, id: Uuid, order: &str) -> Option<RulePlace> {
        match self {
            Self::Sorted(o, key, sort_title) if o == order => {
                Some(RulePlace::Sorted(WorksAfter { key, sort_title, id }))
            }
            Self::Shuffled(o, at) if o == order => Some(RulePlace::Shuffled { at, id }),
            _ => None,
        }
    }
}

/// A rule's own order, as a place names it: a place made in another (the
/// rule changed meanwhile) isn't one in this.
pub(crate) fn rule_order(rule: &SmartRule) -> String {
    format!("rule:{}:{}", rule.sort, if rule.descending { "desc" } else { "asc" })
}

/// How many works the preview shows.
const PREVIEW_WORKS: u32 = 8;

/// A collection, as a profile sees it.
#[derive(Serialize, ToSchema)]
pub(crate) struct CollectionInfo {
    id: Uuid,
    library: Uuid,
    /// Its name: a built-in one's in the request's language until an
    /// administrator renames it.
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
    /// How many works it holds that the profile may see.
    count: i64,
    /// Its cover as the profile sees it: the poster chosen, else one
    /// composed from its first works' posters; none when it holds nothing
    /// for the profile (the client draws its empty cover).
    #[serde(skip_serializing_if = "Option::is_none")]
    poster: Option<PictureInfo>,
    /// Its page's backdrop: the one chosen, else its first work's; none
    /// when None was chosen, or none of its first works has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    backdrop: Option<PictureInfo>,
    /// Whether part of its rule is about the person looking, so each
    /// person sees their own ("Made for whoever is looking").
    for_whoever_is_looking: bool,
    /// The order it lists in by default: `custom` (its own, or its
    /// rule's), `release`, `title` or `added`.
    sort: String,
    /// What only administrators read.
    #[serde(skip_serializing_if = "Option::is_none")]
    made: Option<MadeInfo>,
}

/// How a collection is made, and where it's pinned: for administrators.
#[derive(Serialize, ToSchema)]
pub(crate) struct MadeInfo {
    /// `manual` (works chosen) or `smart` (a rule).
    kind: String,
    /// One of the four Bosh starts each library with: `recently_added`,
    /// `recently_released`, `top_rated` or `top_unwatched`.
    #[serde(skip_serializing_if = "Option::is_none")]
    builtin: Option<String>,
    /// Whether a built-in one was renamed: its name is then the same in
    /// every language.
    renamed: bool,
    /// A smart one's rule, as it's kept (catalog.md#smart-rules).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    rule: Option<serde_json::Value>,
    /// The tool that keeps it, as its token is named: what's changed here
    /// lasts until its next run. Empty when the token has no name.
    #[serde(skip_serializing_if = "Option::is_none")]
    kept_by: Option<String>,
    /// Its row on Home, from 1, if it's on Home.
    #[serde(skip_serializing_if = "Option::is_none")]
    home_row: Option<i64>,
    /// Its row on its library's home, from 1, if it's there.
    #[serde(skip_serializing_if = "Option::is_none")]
    library_row: Option<i64>,
}

/// A page of a library's collections.
#[derive(Serialize, ToSchema)]
pub(crate) struct CollectionList {
    /// In the order asked.
    items: Vec<CollectionInfo>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

/// Which of a library's collections, in which order.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct CollectionsQuery {
    /// `title` (A to Z, the default), `added` (newest first) or `updated`
    /// (last changed first).
    sort: Option<String>,
    /// Only those whose name holds these words, as typed; accents and case
    /// don't count.
    q: Option<String>,
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// A page's `next`, in the same order: the page after it.
    after: Option<String>,
}

/// A collection's name for people: a built-in one's in `language` until
/// it's renamed.
pub(crate) fn title_of(collection: &Collection, language: Lang) -> String {
    match &collection.builtin {
        Some(builtin) if !collection.renamed => {
            built_in_key(builtin).map_or_else(|| collection.title.clone(), |k| language.t(k))
        }
        _ => collection.title.clone(),
    }
}

/// A built-in collection's name, as a key.
fn built_in_key(builtin: &str) -> Option<&'static str> {
    Some(match builtin {
        "recently_added" => "builtIn.recently_added",
        "recently_released" => "builtIn.recently_released",
        "top_rated" => "builtIn.top_rated",
        "top_unwatched" => "builtIn.top_unwatched",
        _ => return None,
    })
}

/// `collections` as `profile` sees them, through `access`: those left with
/// nothing for it left out, unless `admin` (administrators keep them) or
/// only their conditions about the person looking empty them.
pub(crate) async fn infos(
    state: &AppState,
    language: Lang,
    profile: Uuid,
    access: &Access,
    collections: Vec<Collection>,
    admin: bool,
) -> Result<Vec<CollectionInfo>, CatalogError> {
    let collections: Vec<Collection> = collections.into_iter().filter(|c| access.sees_library(c.library)).collect();
    let mut looks = state.catalog.collection_looks(access, profile, &collections).await?;
    let mut infos = Vec::with_capacity(collections.len());
    for collection in collections {
        let look = looks.remove(&collection.id).unwrap_or_default();
        if look.count == 0 && !admin && !state.catalog.listed_when_empty(access, profile, &collection).await? {
            continue;
        }
        let owner = format!("/api/v1/collections/{}", collection.id);
        // Empty for the profile, it has no picture (its own aside).
        let poster = look
            .poster
            .filter(|p| look.count > 0 || !matches!(p, catalog::Cover::Composed(_)))
            .map(|p| cover_info(&owner, "poster", p));
        let backdrop = look.backdrop.map(|b| cover_info(&owner, "backdrop", b));
        infos.push(info(collection, language, look.count, poster, backdrop, admin));
    }
    Ok(infos)
}

fn info(
    collection: Collection,
    language: Lang,
    count: i64,
    poster: Option<PictureInfo>,
    backdrop: Option<PictureInfo>,
    admin: bool,
) -> CollectionInfo {
    let title = title_of(&collection, language);
    let viewer = collection.rule.as_ref().is_some_and(SmartRule::for_the_viewer);
    let made = admin.then(|| MadeInfo {
        kind: collection.kind.name().to_owned(),
        builtin: collection.builtin.clone(),
        renamed: collection.renamed,
        rule: collection.rule.as_ref().map(SmartRule::to_json),
        kept_by: collection.kept_by.map(|_| collection.kept_by_name.clone().unwrap_or_default()),
        home_row: collection.home_position,
        library_row: collection.library_position,
    });
    CollectionInfo {
        id: collection.id,
        library: collection.library,
        title,
        summary: collection.summary,
        count,
        poster,
        backdrop,
        for_whoever_is_looking: viewer,
        sort: collection.sort,
        made,
    }
}

/// The collection `id` if `viewer` may see it: in a library it sees, with
/// something in it for it (or emptied only by its conditions about the
/// person looking);
/// administrators see every one.
async fn visible(
    state: &AppState,
    viewer: &Viewer,
    access: &Access,
    id: Uuid,
) -> Result<Option<(Collection, i64)>, CatalogError> {
    let Some(collection) = state.catalog.collection(id).await?.filter(|c| access.sees_library(c.library)) else {
        return Ok(None);
    };
    let (_, count) = state.catalog.collection_works(access, viewer.profile, &collection, None, 0, 1).await?;
    if count == 0 && !viewer.admin && !state.catalog.listed_when_empty(access, viewer.profile, &collection).await? {
        return Ok(None);
    }
    Ok(Some((collection, count)))
}

async fn signed_in(state: &AppState, headers: &HeaderMap) -> Result<(Viewer, Access), Box<Response>> {
    let Some(viewer) = state.auth.viewer(headers).await else {
        return Err(Box::new(ApiError::unauthorized().into_response()));
    };
    let effective = crate::profile_limits::effective(state, &viewer).await?;
    Ok((viewer, effective.access))
}

/// A library's collections, as the signed-in profile sees them, in the
/// order asked, a page at a time: one left with nothing for it isn't
/// listed (one whose rule is about the person looking is). Administrators
/// see every one, with how it's made. No total: what each holds for the
/// profile is worked out only for the page.
#[utoipa::path(
    get,
    path = "/libraries/{id}/collections",
    operation_id = "list_collections",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The library's id"), CollectionsQuery),
    responses(
        (status = 200, description = "A page of the library's collections", body = CollectionList),
        (status = 400, description = "The query can't be read, or `limit` or `after` can't be used", body = ApiError),
        (status = 422, description = "There's no such order, or the search is too long", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<CollectionsQuery>, QueryRejection>,
) -> Response {
    let (viewer, access) = match signed_in(&state, &headers).await {
        Ok(found) => found,
        Err(response) => return *response,
    };
    let Ok(Path(library)) = id else { return ApiError::not_found().into_response() };
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.badListQuery").into_response();
    };
    let (order, code) = match query.sort.as_deref() {
        None | Some("title") => (CollectionOrder::Title, "title"),
        Some("added") => (CollectionOrder::Added, "added"),
        Some("updated") => (CollectionOrder::Updated, "updated"),
        Some(_) => return ApiError::invalid("sort", "catalog.collections.noSuchSort").into_response(),
    };
    let limit = match paging::limit(query.limit) {
        Ok(limit) => usize::try_from(limit).unwrap_or(usize::MAX),
        Err(response) => return *response,
    };
    // Where the page before ended, in this order: its last collection's
    // time made or changed, its sort title, and its id.
    let after = match paging::after::<(String, i64, String)>(query.after.as_deref()) {
        Ok(None) => None,
        Ok(Some((id, (asked, at, sort_title)))) if asked == code => Some(CollectionsAfter { at, sort_title, id }),
        Ok(Some(_)) => return paging::bad_after(),
        Err(response) => return *response,
    };
    let wanted = query.q.as_deref().map(str::trim).unwrap_or_default();
    if wanted.chars().count() > catalog::QUERY_AT_MOST {
        return ApiError::invalid("q", "catalog.collections.queryTooLong").into_response();
    }
    // A search with nothing a name could hold (only punctuation) finds
    // nothing, rather than everything.
    let searching = !wanted.is_empty();
    let wanted = catalog::fold(wanted).join(" ");
    if !access.sees_library(library) {
        return ApiError::not_found().into_response();
    }
    match state.catalog.library(library).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    let answer = async {
        let collections = state.catalog.library_collections_after(library, order, after.as_ref()).await?;
        // By the name people read: a built-in one's in their language.
        let mut found = collections.into_iter().filter(|c| {
            !searching || (!wanted.is_empty() && catalog::fold(&title_of(c, language)).join(" ").contains(&wanted))
        });
        // What each holds for the profile is read a few at a time, to one
        // more than the page, so one left with nothing is passed over.
        let mut read: HashMap<Uuid, Collection> = HashMap::new();
        let mut items = Vec::with_capacity(limit + 1);
        while items.len() <= limit {
            let some: Vec<Collection> = found.by_ref().take(limit + 1 - items.len()).collect();
            if some.is_empty() {
                break;
            }
            read.extend(some.iter().map(|c| (c.id, c.clone())));
            items.extend(infos(&state, language, viewer.profile, &access, some, viewer.admin).await?);
        }
        let next = if items.len() > limit {
            items.truncate(limit);
            items.last().and_then(|last| read.get(&last.id)).map(|c| {
                let place = CollectionsAfter::of(c, order);
                paging::write_keys(place.id, &(code, place.at, place.sort_title))
            })
        } else {
            None
        };
        Ok::<_, CatalogError>(CollectionList { items, next })
    };
    match answer.await {
        Ok(list) => Json(list).into_response(),
        Err(err) => internal(&err),
    }
}

/// One collection, as the signed-in profile sees it.
#[utoipa::path(
    get,
    path = "/collections/{id}",
    operation_id = "get_collection",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id")),
    responses(
        (status = 200, description = "The collection", body = CollectionInfo),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such collection, or nothing in it for the profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let (viewer, access) = match signed_in(&state, &headers).await {
        Ok(found) => found,
        Err(response) => return *response,
    };
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let found = match visible(&state, &viewer, &access, id).await {
        Ok(Some((collection, _))) => collection,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    match infos(&state, language, viewer.profile, &access, vec![found], true).await {
        Ok(mut infos) => match infos.pop() {
            Some(mut info) => {
                if !viewer.admin {
                    info.made = None;
                }
                Json(info).into_response()
            }
            None => ApiError::not_found().into_response(),
        },
        Err(err) => internal(&err),
    }
}

/// A page of a collection's works.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct WorksPage {
    /// `release`, `title` or `added`; its own order (or its rule's) unless
    /// asked.
    sort: Option<String>,
    /// 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// A page's `next`, in the same order: the page after it.
    after: Option<String>,
}

/// A page of works.
#[derive(Serialize, ToSchema)]
pub(crate) struct WorkPage {
    items: Vec<WorkInfo>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every one the profile sees.
    total: i64,
}

/// The works of a collection the signed-in profile sees, in its order (or
/// the one asked), a page at a time.
#[utoipa::path(
    get,
    path = "/collections/{id}/works",
    operation_id = "list_collection_works",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id"), WorksPage),
    responses(
        (status = 200, description = "A page of its works", body = WorkPage),
        (status = 400, description = "The page can't be read: `limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such collection, or nothing in it for the profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn works(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    page: Result<Query<WorksPage>, QueryRejection>,
) -> Response {
    let (viewer, access) = match signed_in(&state, &headers).await {
        Ok(found) => found,
        Err(response) => return *response,
    };
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Query(page)) = page else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.badQuery").into_response();
    };
    let limit = match paging::limit(page.limit) {
        Ok(limit) => limit,
        Err(response) => return *response,
    };
    let sort = match page.sort.as_deref() {
        None | Some("custom") => None,
        Some(sort @ ("release" | "title" | "added")) => Some(sort),
        Some(_) => return ApiError::invalid("sort", "catalog.collections.noSuchSort").into_response(),
    };
    let after = match paging::after::<ListPlace>(page.after.as_deref()) {
        Ok(after) => after,
        Err(response) => return *response,
    };
    let collection = match visible(&state, &viewer, &access, id).await {
        Ok(Some((collection, _))) => collection,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    // The order the page is in, as its places name it: the one asked, else
    // the collection's, else its rule's own.
    let order = match (sort.unwrap_or(&collection.sort), &collection.rule) {
        ("custom", Some(rule)) => rule_order(rule),
        (order, _) => order.to_owned(),
    };
    let order = order.as_str();
    // A place in this order, in this kind of collection; else not one.
    let after = match after {
        None => None,
        Some((id, ListPlace::Fixed(o, keys, position))) if o == order && collection.rule.is_none() => {
            Some(CollectionPlace::Fixed { keys, position, id })
        }
        Some((id, place)) => match place.rule(id, order).filter(|_| collection.rule.is_some()) {
            Some(place) => Some(CollectionPlace::Rule(place)),
            None => return paging::bad_after(),
        },
    };
    let answer = async {
        let Some(found) = state
            .catalog
            .collection_works_after(&access, viewer.profile, &collection, sort, after.as_ref(), limit)
            .await?
        else {
            return Ok(None);
        };
        let items = in_order(&state, viewer.profile, &access, &found.items).await?;
        let next = found.next.map(|place| match place {
            CollectionPlace::Rule(place) => {
                let (id, place) = ListPlace::of_rule(place, order);
                paging::write_keys(id, &place)
            }
            CollectionPlace::Fixed { keys, position, id } => {
                paging::write_keys(id, &ListPlace::Fixed(order.to_owned(), keys, position))
            }
        });
        Ok::<_, CatalogError>(Some(WorkPage { items, next, total: found.total }))
    };
    match answer.await {
        Ok(Some(page)) => Json(page).into_response(),
        Ok(None) => paging::bad_after(),
        Err(err) => internal(&err),
    }
}

/// `ids` as cards, in their order, those `access` doesn't see left out.
pub(crate) async fn in_order(
    state: &AppState,
    profile: Uuid,
    access: &Access,
    ids: &[Uuid],
) -> Result<Vec<WorkInfo>, CatalogError> {
    let mut found = state.catalog.work_summaries(access, ids).await?;
    let works = ids.iter().filter_map(|id| found.remove(id)).collect();
    cards(state, profile, access, works, false).await
}

/// A new collection in a library.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewCollectionRequest {
    /// 1 to 200 characters. A built-in one's may be left out, for its own
    /// name in each profile's language.
    #[serde(default)]
    title: Option<String>,
    /// Up to 4,000 characters.
    #[serde(default)]
    summary: Option<String>,
    /// A smart collection's rule (catalog.md#smart-rules); none for works
    /// chosen by hand.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    rule: Option<serde_json::Value>,
    /// The works of one chosen by hand, in order: at most 1,000.
    #[serde(default)]
    works: Vec<Uuid>,
    /// One of the four Bosh starts with, made again: `recently_added`,
    /// `recently_released`, `top_rated` or `top_unwatched`. It takes its
    /// own rule.
    #[serde(default)]
    builtin: Option<String>,
    /// Put it last on Home's rows.
    #[serde(default)]
    on_home: bool,
    /// Put it last on its library's home.
    #[serde(default)]
    on_library_home: bool,
}

/// Makes a collection in a library: works chosen by hand, a rule, or one
/// of the built-in ones again. A rule is checked first, and what's wrong
/// with it is said where it is (`details.condition`, `details.part`,
/// `details.suggestion`).
#[utoipa::path(
    post,
    path = "/libraries/{id}/collections",
    operation_id = "add_collection",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The library's id")),
    request_body = NewCollectionRequest,
    responses(
        (status = 201, description = "Made", body = CollectionInfo),
        (status = 400, description = "The body isn't a collection", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
        (status = 422, description = "A field or the rule can't be used; `details` says where", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<NewCollectionRequest>, JsonRejection>,
) -> Response {
    let viewer = match manager(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Path(library)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.notAChange").into_response();
    };
    match state.catalog.library(library).await {
        Ok(Some(_)) => {}
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    }
    // Checked before anything's written, so a refusal makes nothing.
    for (place, wanted) in [(RowPlace::Home, request.on_home), (RowPlace::Library(library), request.on_library_home)] {
        if let Err(response) = room(&state, place, wanted, false).await {
            return *response;
        }
    }
    let rule = match request.rule.as_ref().map(|rule| checked_rule(&state, rule, library)) {
        Some(checked) => match checked.await {
            Ok(rule) => Some(rule),
            Err(response) => return *response,
        },
        None => None,
    };
    let title = match (&request.title, &request.builtin) {
        (Some(title), _) => title.clone(),
        (None, Some(builtin)) => catalog::built_in_title(builtin).to_owned(),
        (None, None) => String::new(),
    };
    let new = NewCollection {
        library,
        title,
        summary: request.summary,
        rule,
        works: request.works,
        builtin: request.builtin,
        kept_by: None,
    };
    let made = match state.catalog.add_collection(new).await {
        Ok(made) => made,
        Err(err) => return failed(&err),
    };
    if let Err(err) = pin(&state, &made, Some(request.on_home), Some(request.on_library_home)).await {
        // Rows filled meanwhile: nothing's kept, as when they were full
        // before. Otherwise it's made, and the error says what failed.
        if matches!(err, CatalogError::Invalid { why: "catalog.collections.tooManyRows", .. }) {
            if let Err(err) = state.catalog.remove_collection(made.id).await {
                tracing::error!("a collection refused a row can't be taken back: {err}");
            }
        } else {
            crate::libraries::publish(&state, library);
        }
        return failed(&err);
    }
    crate::libraries::publish(&state, library);
    answer_one(&state, language, &viewer, made.id, StatusCode::CREATED).await
}

/// Checks `rule` as an administrator saves it for a collection in
/// `library`.
async fn checked_rule(state: &AppState, rule: &serde_json::Value, library: Uuid) -> Result<SmartRule, Box<Response>> {
    let rule = SmartRule::parse(rule).map_err(|problem| Box::new(rule_problem(&problem)))?;
    state
        .catalog
        .check_rule(&Access::everything(), &rule, catalog::RuleScope::Library(library), true)
        .await
        .map_err(|err| Box::new(failed(&err)))?;
    Ok(rule)
}

/// A refused rule, said where it's wrong.
pub(crate) fn rule_problem(problem: &catalog::RuleProblem) -> Response {
    ApiError::new(ErrorCode::Invalid, problem.why.clone())
        .with_details(serde_json::json!({
            "condition": problem.condition,
            "part": problem.part,
            "suggestion": problem.suggestion,
        }))
        .into_response()
}

/// A catalog refusal as its answer: a field or a rule that can't be
/// used, or the server's own failure.
pub(crate) fn failed(err: &CatalogError) -> Response {
    match err {
        CatalogError::Invalid { field, why } => ApiError::invalid(field, *why).into_response(),
        CatalogError::Rule(problem) => rule_problem(problem),
        err => {
            tracing::error!("a collection or a playlist can't be kept: {err}");
            ApiError::new(ErrorCode::Internal, "catalog.collections.notKept").into_response()
        }
    }
}

/// Refused when a collection is to go on `place`'s rows, isn't there yet,
/// and the rows are full.
async fn room(state: &AppState, place: RowPlace, wanted: bool, there: bool) -> Result<(), Box<Response>> {
    let field = if place == RowPlace::Home { "on_home" } else { "on_library_home" };
    if !wanted || there {
        return Ok(());
    }
    match state.catalog.row_collections(place).await {
        Ok(rows) if rows.len() >= catalog::ROWS_AT_MOST => {
            Err(Box::new(ApiError::invalid(field, "catalog.collections.tooManyRows").into_response()))
        }
        Ok(_) => Ok(()),
        Err(err) => Err(Box::new(internal(&err))),
    }
}

/// Puts `collection` on Home's rows or its library's home, last, or takes
/// it off: `None` leaves it as it is. Each place is changed in one step, so
/// pins at the same moment can't fill a place past its limit; a place
/// found full is refused on its field.
async fn pin(
    state: &AppState,
    collection: &Collection,
    home: Option<bool>,
    library_home: Option<bool>,
) -> Result<(), CatalogError> {
    for (place, wanted, there, field) in [
        (RowPlace::Home, home, collection.home_position.is_some(), "on_home"),
        (RowPlace::Library(collection.library), library_home, collection.library_position.is_some(), "on_library_home"),
    ] {
        let Some(wanted) = wanted.filter(|wanted| *wanted != there) else { continue };
        if state.catalog.pin_row(place, collection.id, wanted).await? == Some(false) {
            return Err(CatalogError::Invalid { field, why: "catalog.collections.tooManyRows" });
        }
    }
    Ok(())
}

async fn answer_one(state: &AppState, language: Lang, viewer: &Viewer, id: Uuid, status: StatusCode) -> Response {
    let found = match state.catalog.collection(id).await {
        Ok(Some(found)) => found,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    match infos(state, language, viewer.profile, &Access::everything(), vec![found], true).await {
        Ok(mut infos) => match infos.pop() {
            Some(info) => (status, Json(info)).into_response(),
            None => ApiError::not_found().into_response(),
        },
        Err(err) => internal(&err),
    }
}

/// What changes in a collection; a field not sent stays.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CollectionChangeRequest {
    /// 1 to 200 characters: a built-in one is then named so in every
    /// language.
    title: Option<String>,
    /// Null clears it.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    summary: Option<Option<String>>,
    /// A new rule, making it smart; null makes a smart one a fixed list of
    /// what its rule finds now. Not for a box set.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<Object>)]
    rule: Option<Option<serde_json::Value>>,
    /// `custom`, `release`, `title` or `added`.
    sort: Option<String>,
    /// On Home's rows (last), or off.
    on_home: Option<bool>,
    /// On its library's home (last), or off.
    on_library_home: Option<bool>,
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(field: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(field).map(Some)
}

/// Changes a collection: its name, summary, rule, order, and
/// whether it's on Home or its library's home. One a tool keeps is changed
/// too, and the tool puts it back at its next run.
#[utoipa::path(
    patch,
    path = "/collections/{id}",
    operation_id = "change_collection",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id")),
    request_body = CollectionChangeRequest,
    responses(
        (status = 200, description = "Changed", body = CollectionInfo),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such collection", body = ApiError),
        (status = 422, description = "A field or the rule can't be used; `details` says where", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<CollectionChangeRequest>, JsonRejection>,
) -> Response {
    let viewer = match manager(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.notAChange").into_response();
    };
    let before = match state.catalog.collection(id).await {
        Ok(Some(before)) => before,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    for (place, wanted, there) in [
        (RowPlace::Home, request.on_home, before.home_position.is_some()),
        (RowPlace::Library(before.library), request.on_library_home, before.library_position.is_some()),
    ] {
        if let Err(response) = room(&state, place, wanted == Some(true), there).await {
            return *response;
        }
    }
    let rule = match request.rule {
        Some(Some(rule)) => match checked_rule(&state, &rule, before.library).await {
            Ok(rule) => Some(Some(rule)),
            Err(response) => return *response,
        },
        Some(None) => Some(None),
        None => None,
    };
    let change = CollectionChange {
        title: request.title,
        summary: request.summary,
        rule,
        sort: request.sort,
        kept_by: None,
        by: Some(viewer.profile),
    };
    let changed = match state.catalog.change_collection(id, change).await {
        Ok(Some(changed)) => changed,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return failed(&err),
    };
    let pinned = pin(&state, &changed, request.on_home, request.on_library_home).await;
    // What changed before a refusal stays changed: others are told.
    crate::libraries::publish(&state, changed.library);
    if let Err(err) = pinned {
        return failed(&err);
    }
    answer_one(&state, language, &viewer, id, StatusCode::OK).await
}

/// Deletes a collection; its works stay. A built-in one can be made again
/// with New collection; a box set is made again at the next match unless
/// its library's "Make collections from TMDB" is off.
#[utoipa::path(
    delete,
    path = "/collections/{id}",
    operation_id = "remove_collection",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such collection", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let library = match state.catalog.collection(id).await {
        Ok(Some(found)) => found.library,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    match state.catalog.remove_collection(id).await {
        Ok(true) => {
            crate::libraries::publish(&state, library);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// Works to add to a collection or a playlist.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct WorksRequest {
    /// In order: at most 1,000.
    works: Vec<Uuid>,
}

/// How many were added.
#[derive(Serialize, ToSchema)]
pub(crate) struct Added {
    added: usize,
}

/// Adds works to a collection chosen by hand, at its end, in order: those
/// in it already stay where they are. Each must be a movie, show or
/// episode in its library.
#[utoipa::path(
    post,
    path = "/collections/{id}/works",
    operation_id = "add_to_collection",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id")),
    request_body = WorksRequest,
    responses(
        (status = 200, description = "Added", body = Added),
        (status = 400, description = "The body isn't works", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such collection", body = ApiError),
        (status = 422, description = "It's smart or a box set, or a work isn't in its library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add_works(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<WorksRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.notWorks").into_response();
    };
    match state.catalog.add_to_collection(id, &request.works, None).await {
        Ok(Some(added)) => Json(Added { added }).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// Takes a work out of a collection chosen by hand.
#[utoipa::path(
    delete,
    path = "/collections/{id}/works/{work}",
    operation_id = "remove_from_collection",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id"), ("work" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 204, description = "Taken out"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such collection, or the work isn't in it", body = ApiError),
        (status = 422, description = "It's smart or a box set", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn remove_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path((id, work))) = ids else { return ApiError::not_found().into_response() };
    match state.catalog.remove_from_collection(id, &[work], None).await {
        Ok(Some(0) | None) => ApiError::not_found().into_response(),
        Ok(Some(_)) => StatusCode::NO_CONTENT.into_response(),
        Err(err) => failed(&err),
    }
}

/// Where to move an entry to: `index` or `after`, one of them.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MoveRequest {
    /// Its new place, from 0; past the end is last.
    #[serde(default)]
    pub(crate) index: Option<usize>,
    /// Right after this entry (a playlist's) or work (a collection's): a
    /// list shown a page at a time moves as it's seen, what isn't loaded
    /// staying where it is.
    #[serde(default)]
    pub(crate) after: Option<Uuid>,
}

impl MoveRequest {
    /// Where it asks for; `None` unless it names one place.
    pub(crate) fn to(&self) -> Option<MoveTo> {
        match (self.index, self.after) {
            (Some(index), None) => Some(MoveTo::Index(index)),
            (None, Some(after)) => Some(MoveTo::After(after)),
            _ => None,
        }
    }
}

/// Moves a work to a new place in a collection chosen by hand: its own
/// order becomes the one it lists in.
#[utoipa::path(
    put,
    path = "/collections/{id}/works/{work}/position",
    operation_id = "move_in_collection",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id"), ("work" = Uuid, Path, description = "The work's id")),
    request_body = MoveRequest,
    responses(
        (status = 204, description = "Moved"),
        (status = 400, description = "The body isn't a place", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such collection, or the work isn't in it", body = ApiError),
        (status = 422, description = "It's smart or a box set", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn move_work(
    State(state): State<AppState>,
    headers: HeaderMap,
    ids: Result<Path<(Uuid, Uuid)>, PathRejection>,
    request: Result<Json<MoveRequest>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path((id, work))) = ids else { return ApiError::not_found().into_response() };
    let Some(to) = request.ok().and_then(|Json(request)| request.to()) else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.notAChange").into_response();
    };
    match state.catalog.move_in_collection(id, work, to).await {
        Ok(Some(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// The collections a work is in, that the signed-in profile sees: for its
/// page's "In collections" shelf.
#[utoipa::path(
    get,
    path = "/works/{id}/collections",
    operation_id = "list_work_collections",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The work's id")),
    responses(
        (status = 200, description = "Its collections, by title", body = Vec<CollectionInfo>),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn of_work(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(work)) = id else { return ApiError::not_found().into_response() };
    let effective = match crate::profile_limits::seen(&state, &viewer, work).await {
        Ok(effective) => effective,
        Err(response) => return *response,
    };
    let access = effective.access;
    let answer = async {
        let ids = state.catalog.collections_of_work(&access, work).await?;
        let mut collections = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(found) = state.catalog.collection(id).await? {
                collections.push(found);
            }
        }
        infos(&state, language, viewer.profile, &access, collections, false).await
    };
    match answer.await {
        Ok(mut items) => {
            if viewer.admin {
                // How it's made stays on its own page.
                for item in &mut items {
                    item.made = None;
                }
            }
            Json(items).into_response()
        }
        Err(err) => internal(&err),
    }
}

/// A rule to count, for the editor's preview.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CountRequest {
    #[schema(value_type = Object)]
    rule: serde_json::Value,
    /// The library a collection's rule is for; none for a playlist's,
    /// which finds works in every library the profile sees.
    #[serde(default)]
    library: Option<Uuid>,
    /// Count as this profile ("See it as"): administrators only.
    #[serde(default)]
    profile: Option<Uuid>,
}

/// What a rule finds.
#[derive(Serialize, ToSchema)]
pub(crate) struct CountAnswer {
    /// How many it finds, after its limit.
    total: i64,
    /// Its first eight.
    items: Vec<WorkInfo>,
    /// Whether part of it is about the person looking.
    for_whoever_is_looking: bool,
}

/// Counts what a rule finds, for the editor's preview: for the signed-in
/// profile, or for another an administrator names, with its limits as
/// always, and its first works. The rule is checked as it would be saved:
/// labels only for administrators and an account's main profile, a
/// collection's only by administrators.
#[utoipa::path(
    post,
    path = "/rules/count",
    operation_id = "count_rule",
    tag = "collections",
    request_body = CountRequest,
    responses(
        (status = 200, description = "What it finds", body = CountAnswer),
        (status = 400, description = "The body isn't a rule to count", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "A collection's rule, or another profile, from someone not an administrator", body = ApiError),
        (status = 404, description = "There's no such library or profile", body = ApiError),
        (status = 422, description = "The rule can't be used; `details` says where", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn count(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<CountRequest>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.rules.notARule").into_response();
    };
    if (request.library.is_some() || request.profile.is_some()) && !viewer.admin {
        return ApiError::new(ErrorCode::Forbidden, "errors.adminsOnly").into_response();
    }
    let rule = match SmartRule::parse(&request.rule) {
        Ok(rule) => rule,
        Err(problem) => return rule_problem(&problem),
    };
    let labels = match crate::profile_limits::sees_labels(&state, &viewer).await {
        Ok(labels) => labels,
        Err(response) => return *response,
    };
    // Whose count: the asker's, or the profile named.
    let (profile, access) = match request.profile.filter(|p| *p != viewer.profile) {
        Some(other) => match state.accounts.household_profile(other).await {
            Ok(Some(found)) => match state.seer.effective(found.id, found.role.is_admin()).await {
                Ok(effective) => (found.id, effective.access),
                Err(err) => {
                    tracing::error!("a profile's limits can't be read: {err}");
                    return ApiError::new(ErrorCode::Internal, "limits.unreadable").into_response();
                }
            },
            Ok(None) => return ApiError::not_found().into_response(),
            Err(err) => {
                tracing::error!("a profile can't be read: {err}");
                return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
            }
        },
        None => match crate::profile_limits::effective(&state, &viewer).await {
            Ok(effective) => (viewer.profile, effective.access),
            Err(response) => return *response,
        },
    };
    let scope = match request.library {
        Some(library) => {
            match state.catalog.library(library).await {
                Ok(Some(_)) => {}
                Ok(None) => return ApiError::not_found().into_response(),
                Err(err) => return internal(&err),
            }
            catalog::RuleScope::Library(library)
        }
        None => catalog::RuleScope::Everywhere,
    };
    // Names are checked as the asker sees them, as saving checks them: a
    // person or a tag the profile seen as can't see counts nothing for it,
    // which isn't a mistake in the rule.
    let checked_as = if viewer.admin { Access::everything() } else { access.clone() };
    if let Err(err) = state.catalog.check_rule(&checked_as, &rule, scope, labels).await {
        return failed(&err);
    }
    let answer = async {
        let found = state.catalog.evaluate_rule(&access, profile, &rule, scope, 0, PREVIEW_WORKS).await?;
        let ids: Vec<Uuid> = found.items.iter().map(|w| w.id).collect();
        let items = in_order(&state, profile, &access, &ids).await?;
        Ok::<_, CatalogError>(CountAnswer { total: found.total, items, for_whoever_is_looking: rule.for_the_viewer() })
    };
    match answer.await {
        Ok(answer) => Json(answer).into_response(),
        Err(err) => failed(&err),
    }
}

/// A place's rows, in order.
#[derive(Serialize, ToSchema)]
pub(crate) struct RowList {
    /// Its collections, in their rows' order, for everyone.
    items: Vec<CollectionInfo>,
}

/// The rows of a place, in a new order.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RowsRequest {
    /// Every collection to be a row there, in order: those left out are
    /// taken off. At most 50.
    collections: Vec<Uuid>,
}

async fn rows_of(state: &AppState, language: Lang, viewer: &Viewer, place: RowPlace) -> Response {
    let answer = async {
        let collections = state.catalog.row_collections(place).await?;
        infos(state, language, viewer.profile, &Access::everything(), collections, true).await
    };
    match answer.await {
        Ok(items) => Json(RowList { items }).into_response(),
        Err(err) => internal(&err),
    }
}

async fn set_rows_of(
    state: &AppState,
    language: Lang,
    viewer: &Viewer,
    place: RowPlace,
    request: Result<Json<RowsRequest>, JsonRejection>,
) -> Response {
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.notRows").into_response();
    };
    match state.catalog.set_rows(place, &request.collections).await {
        Ok(true) => {}
        Ok(false) => return ApiError::invalid("collections", "catalog.collections.notARow").into_response(),
        Err(err) => return failed(&err),
    }
    match place {
        RowPlace::Library(library) => crate::libraries::publish(state, library),
        RowPlace::Home => {
            state.hub.publish(crate::events::Event::works_changed_anywhere());
        }
    }
    rows_of(state, language, viewer, place).await
}

/// The collections on Home's rows, in order, for administrators arranging
/// them. Continue Watching, My List and Live TV now always come first.
#[utoipa::path(
    get,
    path = "/rows/home",
    operation_id = "get_home_rows",
    tag = "collections",
    responses(
        (status = 200, description = "Home's rows", body = RowList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn home_rows(State(state): State<AppState>, language: Lang, headers: HeaderMap) -> Response {
    match manager(&state, &headers).await {
        Ok(viewer) => rows_of(&state, language, &viewer, RowPlace::Home).await,
        Err(response) => *response,
    }
}

/// Puts collections on Home's rows in this order, taking off the rest:
/// the same for everyone.
#[utoipa::path(
    put,
    path = "/rows/home",
    operation_id = "set_home_rows",
    tag = "collections",
    request_body = RowsRequest,
    responses(
        (status = 200, description = "Arranged", body = RowList),
        (status = 400, description = "The body isn't rows", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "A collection isn't there, or is there twice", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_home_rows(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    request: Result<Json<RowsRequest>, JsonRejection>,
) -> Response {
    match manager(&state, &headers).await {
        Ok(viewer) => set_rows_of(&state, language, &viewer, RowPlace::Home, request).await,
        Err(response) => *response,
    }
}

/// The collections on a library's home, in order, for administrators
/// arranging them.
#[utoipa::path(
    get,
    path = "/libraries/{id}/rows",
    operation_id = "get_library_rows",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The library's id")),
    responses(
        (status = 200, description = "The library's rows", body = RowList),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn library_rows(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = match manager(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Path(library)) = id else { return ApiError::not_found().into_response() };
    match state.catalog.library(library).await {
        Ok(Some(_)) => rows_of(&state, language, &viewer, RowPlace::Library(library)).await,
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// Puts the library's collections on its home in this order, taking off
/// the rest.
#[utoipa::path(
    put,
    path = "/libraries/{id}/rows",
    operation_id = "set_library_rows",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The library's id")),
    request_body = RowsRequest,
    responses(
        (status = 200, description = "Arranged", body = RowList),
        (status = 400, description = "The body isn't rows", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such library", body = ApiError),
        (status = 422, description = "A collection isn't the library's, or is there twice", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_library_rows(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<RowsRequest>, JsonRejection>,
) -> Response {
    let viewer = match manager(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Path(library)) = id else { return ApiError::not_found().into_response() };
    match state.catalog.library(library).await {
        Ok(Some(_)) => set_rows_of(&state, language, &viewer, RowPlace::Library(library), request).await,
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

/// Each collection's first works for a row, as `access` sees them: by
/// collection.
pub(crate) async fn row_works(
    state: &AppState,
    profile: Uuid,
    access: &Access,
    collections: &[Collection],
    at_most: u32,
) -> Result<HashMap<Uuid, Vec<Uuid>>, CatalogError> {
    let counts = state.catalog.collection_counts(access, profile, collections, at_most).await?;
    Ok(counts.into_iter().map(|(id, (_, works))| (id, works)).collect())
}

// ---- Its artwork ------------------------------------------------------------

/// A collection's poster or backdrop, as the signed-in profile sees it: the
/// one chosen, else the cover composed from its first works' posters (made
/// now, the first time it's asked for), or its first work's backdrop.
#[utoipa::path(
    get,
    path = "/collections/{id}/artwork/{kind}",
    operation_id = "get_collection_artwork",
    tag = "collections",
    params(
        ("id" = Uuid, Path, description = "The collection's id"),
        ("kind" = String, Path, description = "`poster` or `backdrop`"),
        crate::artwork::PictureQuery,
    ),
    responses(
        (status = 200, description = "The picture", content_type = "image/*", body = crate::artwork::PictureBytes),
        (status = 304, description = "The picture is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such collection, or it has no such picture for the profile", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn artwork(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    query: Result<Query<crate::artwork::PictureQuery>, QueryRejection>,
) -> Response {
    let (viewer, access) = match signed_in(&state, &headers).await {
        Ok(found) => found,
        Err(response) => return *response,
    };
    let Ok(Path((id, kind))) = path else { return ApiError::not_found().into_response() };
    if !matches!(kind.as_str(), "poster" | "backdrop") {
        return ApiError::not_found().into_response();
    }
    let collection = match visible(&state, &viewer, &access, id).await {
        Ok(Some((collection, _))) => collection,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    let look = match state.catalog.collection_looks(&access, viewer.profile, std::slice::from_ref(&collection)).await {
        Ok(mut looks) => looks.remove(&id).unwrap_or_default(),
        Err(err) => return internal(&err),
    };
    let cover = if kind == "poster" { look.poster } else { look.backdrop };
    crate::pictures::serve_cover(&state, &headers, cover, crate::artwork::PictureQuery::of(query)).await
}

/// A collection's poster or backdrop to choose from, and what's chosen.
#[derive(Serialize, ToSchema)]
pub(crate) struct ArtworkSide {
    /// `automatic`, `none` (a backdrop's), `work`, `own` (uploaded or
    /// fetched from a link) or `plex`.
    chosen: String,
    /// The work whose picture is chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    work: Option<Uuid>,
    /// What Automatic shows: the cover composed from its first works'
    /// posters, or its first work's backdrop; none when it has no work
    /// with one.
    #[serde(skip_serializing_if = "Option::is_none")]
    automatic: Option<PictureInfo>,
    /// The picture of its own chosen, uploaded or fetched from a link.
    #[serde(skip_serializing_if = "Option::is_none")]
    own: Option<PictureInfo>,
    /// The one a move from Plex brought.
    #[serde(skip_serializing_if = "Option::is_none")]
    plex: Option<PictureInfo>,
    /// Its first works' pictures of the kind (eight at most), each with
    /// its work.
    works: Vec<ArtworkWork>,
}

/// One of a collection's or a box set's works' pictures, to choose.
#[derive(Serialize, ToSchema)]
pub(crate) struct ArtworkWork {
    work: Uuid,
    title: String,
    picture: PictureInfo,
}

impl ArtworkWork {
    pub(crate) fn new(work: Uuid, title: String, picture: PictureInfo) -> Self {
        Self { work, title, picture }
    }
}

/// A collection's artwork: its poster's and its backdrop's choices.
#[derive(Serialize, ToSchema)]
pub(crate) struct CollectionArtwork {
    poster: ArtworkSide,
    backdrop: ArtworkSide,
}

/// A collection's poster and backdrop to choose from, and what's chosen:
/// Choose artwork's tiles.
#[utoipa::path(
    get,
    path = "/collections/{id}/artwork",
    operation_id = "list_collection_artwork",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id")),
    responses(
        (status = 200, description = "Its artwork's choices", body = CollectionArtwork),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such collection", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn artwork_choices(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
) -> Response {
    let viewer = match manager(&state, &headers).await {
        Ok(viewer) => viewer,
        Err(response) => return *response,
    };
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    match choices(&state, &viewer, id).await {
        Ok(Some(choices)) => Json(choices).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => internal(&err),
    }
}

async fn choices(state: &AppState, viewer: &Viewer, id: Uuid) -> Result<Option<CollectionArtwork>, CatalogError> {
    let catalog = &state.catalog;
    let Some(collection) = catalog.collection(id).await? else { return Ok(None) };
    let access = Access::everything();
    let art = catalog.collection_art(&[id]).await?.remove(&id).unwrap_or_default();
    let (first, _) = catalog.collection_works(&access, viewer.profile, &collection, None, 0, 16).await?;
    let summaries = catalog.work_summaries(&access, &first).await?;
    let automatic = catalog.automatic_cover(&access, viewer.profile, &collection).await?;
    if let Some(cover) = &automatic {
        catalog.remember_covers(&[cover]).await?;
    }
    let mut sides = Vec::with_capacity(2);
    for (kind, choice, plex) in [("poster", art.poster, art.plex_poster), ("backdrop", art.backdrop, art.plex_backdrop)]
    {
        let pictures = catalog.chosen_pictures(&first, kind).await?;
        let mut works: Vec<ArtworkWork> = first
            .iter()
            .filter_map(|w| {
                let picture = pictures.get(w)?;
                let title = summaries.get(w).map(|s| s.title.clone()).unwrap_or_default();
                Some(ArtworkWork { work: *w, title, picture: PictureInfo::new(*w, picture.clone()) })
            })
            .take(catalog::FIRST_WITH_PICTURES)
            .collect();
        let automatic = match kind {
            "poster" => automatic.as_ref().map(|c| crate::pictures::cover_admin_info(c, kind)),
            _ => works.first().map(|w| w.picture.clone()),
        };
        // A work chosen from further down, or since moved there, is still
        // shown as the choice: its tile follows the first works'.
        if let catalog::ArtChoice::Work(chosen) = &choice
            && !works.iter().any(|w| w.work == *chosen)
            && let Some(picture) = catalog.chosen_pictures(std::slice::from_ref(chosen), kind).await?.remove(chosen)
        {
            let title = catalog
                .work_summaries(&access, std::slice::from_ref(chosen))
                .await?
                .remove(chosen)
                .map(|s| s.title)
                .unwrap_or_default();
            works.push(ArtworkWork { work: *chosen, title, picture: PictureInfo::new(*chosen, picture) });
        }
        let (chosen, work, own) = match choice {
            catalog::ArtChoice::Automatic => ("automatic", None, None),
            catalog::ArtChoice::None => ("none", None, None),
            catalog::ArtChoice::Work(work) => ("work", Some(work), None),
            catalog::ArtChoice::Own { source, picture } if source == "plex" => ("plex", None, Some(picture)),
            catalog::ArtChoice::Own { picture, .. } => ("own", None, Some(picture)),
        };
        let own = if chosen == "own" { own.map(crate::pictures::admin_info) } else { None };
        sides.push(ArtworkSide {
            chosen: chosen.to_owned(),
            work,
            automatic,
            own,
            plex: plex.map(crate::pictures::admin_info),
            works,
        });
    }
    let backdrop = sides.pop();
    let poster = sides.pop();
    Ok(poster.zip(backdrop).map(|(poster, backdrop)| CollectionArtwork { poster, backdrop }))
}

/// Choices of a collection's poster and backdrop, those given.
#[derive(Deserialize, ToSchema)]
pub(crate) struct CollectionArtworkChange {
    #[serde(default)]
    poster: Option<crate::pictures::ArtworkPick>,
    #[serde(default)]
    backdrop: Option<crate::pictures::ArtworkPick>,
}

/// Chooses a collection's poster and backdrop, those given, both or
/// neither: Choose artwork's Save. Automatic gives each back to the
/// server's; a picture added is chosen by its hash.
#[utoipa::path(
    patch,
    path = "/collections/{id}/artwork",
    operation_id = "choose_collection_artwork",
    tag = "collections",
    params(("id" = Uuid, Path, description = "The collection's id")),
    request_body = CollectionArtworkChange,
    responses(
        (status = 204, description = "Chosen"),
        (status = 400, description = "The body isn't a choice", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such collection", body = ApiError),
        (status = 422, description = "A choice isn't one of the collection's; nothing is chosen", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn choose_artwork(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<CollectionArtworkChange>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(id)) = id else { return ApiError::not_found().into_response() };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "catalog.collections.notAChange").into_response();
    };
    let mut sets = Vec::with_capacity(2);
    for (field, pick) in [("poster", request.poster), ("backdrop", request.backdrop)] {
        let set = match pick {
            None => None,
            Some(pick) => match art_set(&state, pick).await {
                Some(set) => Some(set),
                None => return ApiError::invalid(field, "catalog.collections.noSuchArtwork").into_response(),
            },
        };
        sets.push(set);
    }
    let backdrop = sets.pop().flatten();
    let poster = sets.pop().flatten();
    let library = match state.catalog.collection(id).await {
        Ok(Some(collection)) => collection.library,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => return internal(&err),
    };
    match state.catalog.set_collection_art(id, poster, backdrop).await {
        Ok(true) => {
            crate::libraries::publish(&state, library);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => ApiError::not_found().into_response(),
        Err(CatalogError::Invalid { field, why }) => ApiError::invalid(field, why).into_response(),
        Err(err) => internal(&err),
    }
}

/// A pick as the catalog takes it; `None` when it names a picture that
/// isn't one added, or isn't a collection's choice (TMDB's).
async fn art_set(state: &AppState, pick: crate::pictures::ArtworkPick) -> Option<catalog::ArtSet> {
    use crate::pictures::ArtworkPick;
    Some(match pick {
        ArtworkPick::Automatic => catalog::ArtSet::Automatic,
        ArtworkPick::None => catalog::ArtSet::None,
        ArtworkPick::Plex => catalog::ArtSet::Plex,
        ArtworkPick::Tmdb => return None,
        ArtworkPick::Work { work } => catalog::ArtSet::Work(work),
        ArtworkPick::Picture { picture, link } => {
            let (width, height) = crate::pictures::added(state, &picture).await?;
            catalog::ArtSet::Own {
                source: if link { "link" } else { "upload" },
                hash: picture,
                width: Some(width),
                height: Some(height),
            }
        }
    })
}
