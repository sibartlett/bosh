//! What every request and answer goes through: its request id and log
//! span, the security headers and `no-store`, the answer while the server
//! stops, and the time limit ([api.md](../../../specs/api.md#headers)).

use axum::Router;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use tracing::Instrument;

use crate::error::{ApiError, ErrorCode};
use crate::{AppState, REQUEST_TIME_LIMIT};

const HEADERS: [(HeaderName, &str); 4] = [
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "same-origin"),
    (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
];

pub(crate) fn around(router: Router<AppState>, state: AppState) -> Router<AppState> {
    router
        .route_layer(middleware::from_fn(record_route))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(state, every_answer))
}

fn is_api(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

async fn every_answer(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let id = state.context.new_request_id();
    // The route's pattern, never the path: media addresses carry keys.
    let span = tracing::info_span!("request", %id, method = %request.method(), route = tracing::field::Empty);
    let started = state.context.clock().elapsed();
    let mut response = if is_api(request.uri().path()) && *state.stopping.borrow() {
        ApiError::unavailable_stopping().into_response()
    } else {
        request.extensions_mut().insert(id);
        next.run(request).instrument(span.clone()).await
    };
    let took = state.context.clock().elapsed().saturating_sub(started);
    let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    span.in_scope(|| tracing::debug!(status = response.status().as_u16(), ms, "answered"));

    let headers = response.headers_mut();
    for (name, value) in HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    if let Ok(id) = HeaderValue::from_str(&id.to_string()) {
        headers.insert(HeaderName::from_static("x-request-id"), id);
    }
    response
}

/// Puts the matched route's pattern on the request's span.
async fn record_route(request: Request, next: Next) -> Response {
    if let Some(route) = request.extensions().get::<MatchedPath>() {
        tracing::Span::current().record("route", route.as_str());
    }
    next.run(request).await
}

async fn not_found(uri: Uri) -> Response {
    if is_api(uri.path()) { ApiError::not_found().into_response() } else { StatusCode::NOT_FOUND.into_response() }
}

async fn method_not_allowed() -> ApiError {
    ApiError::new(ErrorCode::MethodNotAllowed, "That route doesn't take this method.")
}

/// Answers `503` for a request still running after the limit.
pub(crate) async fn time_limit(request: Request, next: Next) -> Response {
    match tokio::time::timeout(REQUEST_TIME_LIMIT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => ApiError::new(ErrorCode::Unavailable, "That took too long. Try again.").into_response(),
    }
}
