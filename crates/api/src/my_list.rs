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
use crate::works::internal;

/// How many works a page of My List holds unless asked.
const PAGE: u32 = 50;
/// The most a page may hold.
const PAGE_AT_MOST: u32 = 200;

/// Whether a work is in My List.
#[derive(Deserialize, ToSchema)]
pub(crate) struct ListChange {
    /// In it, or not. A work already so is left as it is, keeping when it
    /// was added.
    listed: bool,
}

/// Whether a work is in the profile's My List, after a change.
#[derive(Serialize, ToSchema)]
pub(crate) struct ListState {
    listed: bool,
    /// As it was before: what Undo sends.
    was_listed: bool,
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
        (status = 400, description = "The body isn't a change, or My List doesn't hold that work", body = ApiError),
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
        Ok(Some(changed)) => Json(ListState { listed: changed.now, was_listed: changed.was }).into_response(),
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
fn present<'de, D: serde::Deserializer<'de>>(field: D) -> Result<Option<Option<i64>>, D::Error> {
    Option::<i64>::deserialize(field).map(Some)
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
        (status = 400, description = "The body isn't a rating from 1 to 10", body = ApiError),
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
    let bad = || ApiError::new(ErrorCode::BadRequest, "myList.badAfter").into_response();
    let bad_limit = || ApiError::new(ErrorCode::BadRequest, "myList.badLimit").into_response();
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "myList.badQuery").into_response();
    };
    let Some(limit) = u32::try_from(query.limit.unwrap_or(PAGE.into())).ok().filter(|l| (1..=PAGE_AT_MOST).contains(l))
    else {
        return bad_limit();
    };
    let after = match query.after.as_deref().map(read_after) {
        Some(Some(after)) => Some(after),
        Some(None) => return bad(),
        None => None,
    };
    let effective = match crate::profile_limits::effective(&state, &viewer).await {
        Ok(effective) => effective,
        Err(response) => return *response,
    };
    let page = match state.catalog.my_list(&effective.access, viewer.profile, after, limit, true).await {
        Ok(page) => page,
        Err(err) => return internal(&err),
    };
    match cards(&state, viewer.profile, &effective.access, page.items, false).await {
        Ok(items) => Json(MyList {
            items,
            next: page.next.map(|(at, id)| write_after(at, id)),
            total: page.total.unwrap_or_default(),
        })
        .into_response(),
        Err(err) => internal(&err),
    }
}

/// Where a page ends, as `next` carries it: when the last work was added,
/// and its id.
fn write_after(at: i64, id: Uuid) -> String {
    format!("{at}.{}", id.simple())
}

fn read_after(text: &str) -> Option<(i64, Uuid)> {
    let (at, id) = text.split_once('.')?;
    let at: i64 = at.parse().ok().filter(|at| *at >= 0)?;
    Some((at, Uuid::try_parse(id).ok()?))
}

fn failed(err: &CatalogError) -> Response {
    if let CatalogError::Invalid { why, .. } = err {
        return ApiError::new(ErrorCode::BadRequest, *why).into_response();
    }
    tracing::error!("a change to My List or a rating can't be kept: {err}");
    ApiError::new(ErrorCode::Internal, "myList.notKept").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_end_reads_as_it_was_written() {
        let id = Uuid::from_u128(7);
        assert_eq!(read_after(&write_after(1_795_000_000_123, id)), Some((1_795_000_000_123, id)));
        for bad in ["", "1", "x.00000000000000000000000000000007", "-1.00000000000000000000000000000007", "1.zz"] {
            assert_eq!(read_after(bad), None, "{bad}");
        }
    }
}
