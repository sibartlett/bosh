//! The profile's My List and its own ratings (catalog.md#peoples-data,
//! web.md#a-works-page): works saved to watch, listed the latest added
//! first, and a work's rating, 1 to 10. The Jellyfin-compatible API's
//! favorites and likes take the same catalog paths, so the two agree; each
//! change goes out on the event stream as `work_changed`, to the profile
//! alone, with `my_list` or `rating` among its fields.

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use catalog::CatalogError;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::{WorkInfo, cards};
use crate::paging;
use crate::works::internal;

/// Whether a work is in My List.
#[derive(Deserialize, ToSchema)]
pub(crate) struct ListChange {
    /// In it, or not. A work already so is left as it is, keeping when it
    /// was added.
    pub(crate) listed: bool,
}

/// Whether a work is in the profile's My List, after a change.
#[derive(Serialize, ToSchema)]
pub(crate) struct ListState {
    listed: bool,
    /// As it was before: what Undo sends.
    was_listed: bool,
}

impl ListState {
    pub(crate) fn new(changed: catalog::ListChanged) -> Self {
        Self { listed: changed.now, was_listed: changed.was }
    }
}

/// Puts a work in the signed-in profile's My List, or takes it out. Only
/// a work at the top of its tree (a movie, a show) goes in it: a season,
/// an episode or an extra is refused.
#[utoipa::path(
    put,
    path = "/works/{id}/my-list",
    operation_id = "set_work_in_my_list",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    request_body = ListChange,
    responses(
        (status = 200, description = "Changed", body = ListState),
        (status = 400, description = "The body isn't a change", body = ApiError),
        (status = 422, description = "That work can't be in My List", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn set_listed(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<ListChange>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "myList.notAChange").into_response();
    };
    if let Err(response) = crate::profile_limits::seen(&state, &viewer, work).await {
        return *response;
    }
    match state.catalog.set_listed(viewer.profile, work, request.listed).await {
        Ok(Some(changed)) => Json(ListState::new(changed)).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// The profile's rating of a work.
#[derive(Deserialize, ToSchema)]
pub(crate) struct RatingChange {
    /// 1 to 10: a half star is one point, five stars ten. Null clears it;
    /// it must be there, so a body that names no rating clears nothing.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<i64>, required = true)]
    rating: Option<Option<i64>>,
}

/// A field that's there, null or not, as `Some`; one left out stays `None`.
pub(crate) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    field: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(field).map(Some)
}

/// The profile's rating of a work, after a change.
#[derive(Serialize, ToSchema)]
pub(crate) struct RatingState {
    /// 1 to 10; null when it's not rated.
    rating: Option<i64>,
    /// As it was before: what Undo sends.
    was_rating: Option<i64>,
}

/// Sets the signed-in profile's own rating of a work, 1 to 10, or clears
/// it with null. Any kind of work can be rated.
#[utoipa::path(
    put,
    path = "/works/{id}/rating",
    operation_id = "rate_work",
    tag = "libraries",
    params(("id" = Uuid, Path, description = "The work's id")),
    request_body = RatingChange,
    responses(
        (status = 200, description = "Rated", body = RatingState),
        (status = 400, description = "The body isn't a rating", body = ApiError),
        (status = 422, description = "The rating isn't from 1 to 10", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn rate(
    State(state): State<AppState>,
    headers: HeaderMap,
    id: Result<Path<Uuid>, PathRejection>,
    request: Result<Json<RatingChange>, JsonRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path(work)) = id else {
        return ApiError::not_found().into_response();
    };
    let Some(rating) = request.ok().and_then(|Json(request)| request.rating) else {
        return ApiError::new(ErrorCode::BadRequest, "myList.notARating").into_response();
    };
    if let Err(response) = crate::profile_limits::seen(&state, &viewer, work).await {
        return *response;
    }
    match state.catalog.set_rating(viewer.profile, work, rating).await {
        Ok(Some(was)) => Json(RatingState { rating, was_rating: was }).into_response(),
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => failed(&err),
    }
}

/// A page of My List.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct MyListQuery {
    /// How many to list, 1 to 200; 50 unless asked.
    limit: Option<i64>,
    /// A page's `next`: the page after it.
    after: Option<String>,
}

/// A page of the profile's My List.
#[derive(Serialize, ToSchema)]
pub(crate) struct MyList {
    /// The latest added first.
    items: Vec<WorkInfo>,
    /// Passed as `after`, the next page; none at the end.
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
    /// Every work in it the profile sees.
    total: i64,
    /// Titles that aren't here in it, the latest added first, on the
    /// first page, for a profile shown them
    /// (automation.md#titles-that-arent-here); one that's arrived is its
    /// work among `items`. Not counted in `total`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    not_here: Vec<crate::not_here::NotHereCard>,
}

/// The signed-in profile's My List, the latest added first, a page at a
/// time. A work its limits keep from it is never listed or counted.
#[utoipa::path(
    get,
    path = "/my-list",
    operation_id = "list_my_list",
    tag = "libraries",
    params(MyListQuery),
    responses(
        (status = 200, description = "A page of My List", body = MyList),
        (status = 400, description = "`limit` or `after` can't be used", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<MyListQuery>, QueryRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "myList.badQuery").into_response();
    };
    let limit = take!(paging::limit(query.limit));
    // Where the page before ended: when its last work was added, and its id.
    let after = match paging::after::<i64>(query.after.as_deref()) {
        Ok(after) => after.map(|(id, at)| (at, id)),
        Err(response) => return *response,
    };
    let effective = take!(crate::profile_limits::effective(&state, &viewer).await);
    let first = after.is_none();
    let page = match state.catalog.my_list(&effective.access, viewer.profile, after, limit, true).await {
        Ok(page) => page,
        Err(err) => return internal(&err),
    };
    // Kept for a profile no longer shown them, but not listed.
    let not_here = if first && crate::not_here::shown_beside(&state, &viewer, &effective.access).await {
        match state.catalog.listed_titles(viewer.profile).await {
            Ok(titles) => titles.into_iter().map(crate::not_here::card).collect(),
            Err(err) => return internal(&err),
        }
    } else {
        Vec::new()
    };
    match cards(&state, viewer.profile, &effective.access, page.items, false).await {
        Ok(items) => Json(MyList {
            items,
            next: page.next.map(|(at, id)| paging::write_keys(id, &at)),
            total: page.total.unwrap_or_default(),
            not_here,
        })
        .into_response(),
        Err(err) => internal(&err),
    }
}

fn failed(err: &CatalogError) -> Response {
    if let Some(refused) = ApiError::from_catalog(err) {
        return refused.into_response();
    }
    tracing::error!("a change to My List or a rating can't be kept: {err}");
    ApiError::new(ErrorCode::Internal, "myList.notKept").into_response()
}
