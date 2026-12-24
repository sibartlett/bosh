//! What every request and answer goes through: its request id and log
//! span, the security headers and `no-store`, the answer while the server
//! stops, the time limit, browsing's answers compressed, and what its body
//! sends, counted ([api.md](../../../specs/api.md#headers)).

use std::collections::HashSet;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use accounts::{AccountsError, Ended, Forbid};
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use tracing::Instrument;
use utoipa::openapi::OpenApi;

use crate::error::{ApiError, ErrorCode};
use crate::{AppState, PLAY_TIME_LIMIT, REQUEST_TIME_LIMIT, language};

pub(crate) const HEADERS: [(HeaderName, &str); 5] = [
    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (header::X_FRAME_OPTIONS, "DENY"),
    (header::REFERRER_POLICY, "same-origin"),
    (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
    // Kept out of search engines (web.md#shape).
    (HeaderName::from_static("x-robots-tag"), "noindex, nofollow"),
];

/// `router` with what every answer goes through; `document` is its own.
pub(crate) fn around(router: Router<AppState>, document: &OpenApi, state: AppState) -> Router<AppState> {
    let keyed = Arc::new(KeyedRoutes::of(document));
    router
        .route_layer(middleware::from_fn_with_state(state.clone(), password_first))
        // Around it: the session it finds is compared with the profile named.
        .route_layer(middleware::from_fn(for_the_profile_named))
        .route_layer(middleware::from_fn_with_state(state.clone(), why_signed_out))
        .route_layer(middleware::from_fn(record_route))
        // On matched routes only: a path or method that isn't there says so.
        .route_layer(middleware::from_fn_with_state(keyed, only_from_this_site))
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(middleware::from_fn_with_state(state, every_answer))
}

/// Counts what every answer's body sends, for whom its sign-in names or
/// else the address it came from ([`playback::traffic`]), once the server
/// reads its numbers.
pub(crate) fn counted(router: Router, state: AppState) -> Router {
    router.layer(middleware::from_fn_with_state(state, count_what_is_sent))
}

async fn count_what_is_sent(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let Some(machine) = state.machine.get() else { return next.run(request).await };
    let client = proxies::Client::of_request(request.extensions());
    let (response, counter) = machine.traffic().open(client.address, client.path_home, next.run(request)).await;
    response.map(|body| Body::new(Counted { inner: body, counter }))
}

/// A body that counts what it sends, its length and end as the body's.
struct Counted {
    inner: Body,
    counter: playback::traffic::Counter,
}

impl http_body::Body for Counted {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Bytes>, axum::Error>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        if let Poll::Ready(Some(Ok(frame))) = &polled
            && let Some(data) = frame.data_ref()
        {
            self.counter.add(u64::try_from(data.len()).unwrap_or(u64::MAX));
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}

pub(crate) fn is_api(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

async fn every_answer(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let id = state.context.new_request_id();
    // The route's pattern, never the path: media addresses carry keys.
    let span = tracing::info_span!("request", %id, method = %request.method(), route = tracing::field::Empty);
    let started = state.context.clock().elapsed();
    let path = request.uri().path().to_owned();
    let stopping = is_api(&path) && *state.stopping.borrow();
    // A browsing answer is compressed if the request accepts it (compress.rs).
    let compressed = is_api(&path) && crate::compress::may_compress(request.method(), &path);
    let accepts: axum::http::HeaderMap = match compressed {
        true => request
            .headers()
            .get_all(header::ACCEPT_ENCODING)
            .iter()
            .map(|v| (header::ACCEPT_ENCODING, v.clone()))
            .collect(),
        false => axum::http::HeaderMap::new(),
    };
    // Only the API writes words; the web client's files have none. A
    // stopping server's database may be closing, so the request alone
    // says the language then.
    let language = if stopping {
        let asked = request.headers().get(header::ACCEPT_LANGUAGE).and_then(|value| value.to_str().ok());
        Some(language::Lang(i18n::asked(None, None, asked).unwrap_or(i18n::ENGLISH)))
    } else if is_api(&path) {
        Some(language::choose(&state, request.headers()).instrument(span.clone()).await)
    } else {
        None
    };
    let mut response = if stopping {
        ApiError::unavailable_stopping().into_response()
    } else {
        request.extensions_mut().insert(id);
        if let Some(language) = language {
            request.extensions_mut().insert(language);
        }
        id.scope(next.run(request).instrument(span.clone())).await
    };
    if let Some(language) = language {
        response = language::localized_for(in_the_error_shape(response), language, Some(id));
    }
    if compressed {
        response = crate::compress::json(response, &accepts, &state.gzips).await;
    }
    // Until the answer's headers: a stream's body goes on after.
    let took = state.context.clock().elapsed().saturating_sub(started);
    let headers_ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    span.in_scope(|| tracing::debug!(status = response.status().as_u16(), headers_ms, "answered"));

    let headers = response.headers_mut();
    for (name, value) in HEADERS {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    // The client's pages may fetch the check's answer at Bosh's address.
    if headers.get(header::CONTENT_SECURITY_POLICY).is_some_and(crate::web::is_policy)
        && let Some(url) = crate::address::address_url(&state)
        && let Ok(policy) = HeaderValue::from_str(&crate::web::policy_reaching(&url))
    {
        headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    if let Ok(id) = HeaderValue::from_str(&id.to_string()) {
        headers.insert(HeaderName::from_static("x-request-id"), id);
    }
    response
}

/// Whether a request that could change something is the web client's own
/// ([api.md](../../../specs/api.md#signing-in)): another site's page can't
/// send `X-Requested-With` without the server agreeing first, which it
/// never does. A request with a bearer token needs no header: its cookie
/// opens nothing ([`crate::auth::session_token`]).
pub(crate) fn from_this_site(request: &Request) -> bool {
    if request.method().is_safe() || crate::auth::has_bearer(request.headers()) {
        return true;
    }
    request.headers().get("x-requested-with").is_some_and(|v| v.as_bytes() == b"web")
}

/// The operations opened by a key in their address, as each declares
/// (`x-access: key`), by method and route: a cookie opens nothing there,
/// so a call from elsewhere (Radarr's or Sonarr's webhook) needs none of
/// the web client's headers. Read from the routes' own document as the
/// router is built.
#[derive(Debug, PartialEq, Eq)]
struct KeyedRoutes(HashSet<(Method, String)>);

impl KeyedRoutes {
    fn of(document: &OpenApi) -> Self {
        let mut keyed = HashSet::new();
        for (path, item) in &document.paths.paths {
            for (method, operation) in [
                (Method::GET, &item.get),
                (Method::HEAD, &item.head),
                (Method::OPTIONS, &item.options),
                (Method::POST, &item.post),
                (Method::PUT, &item.put),
                (Method::PATCH, &item.patch),
                (Method::DELETE, &item.delete),
            ] {
                let access = operation.as_ref().and_then(|o| o.extensions.as_ref()?.get("x-access"));
                if access.is_some_and(|access| access == "key") {
                    keyed.insert((method, path.clone()));
                }
            }
        }
        Self(keyed)
    }

    fn has(&self, method: &Method, route: &str) -> bool {
        self.0.contains(&(method.clone(), route.to_owned()))
    }
}

/// Refuses an API change that isn't the web client's own, but on an
/// operation opened by its key.
async fn only_from_this_site(State(keyed): State<Arc<KeyedRoutes>>, request: Request, next: Next) -> Response {
    if is_api(request.uri().path()) && !from_this_site(&request) {
        let route = request.extensions().get::<MatchedPath>().map(MatchedPath::as_str);
        if !route.is_some_and(|route| keyed.has(request.method(), route)) {
            return ApiError::new(ErrorCode::Forbidden, "errors.notFromThisSite").into_response();
        }
    }
    next.run(request).await
}

/// The profile a request says it's for: the web client's own, as it
/// began the request (api.md#the-profile-a-request-is-for).
const PROFILE: HeaderName = HeaderName::from_static("x-bosh-profile");

/// The same, in the query, for an address a browser opens by itself with no
/// header of the page's (an `EventSource`).
#[derive(serde::Deserialize)]
struct ProfileNamed {
    for_profile: Option<uuid::Uuid>,
}

/// Holds a request to the profile it names, by its header or else its
/// query: refused with `profile_switched` when its session is on another
/// ([`crate::auth::asked_as`]). A check, never a choice: naming a profile
/// opens nothing. One that names none, or has no session's cookie, goes on
/// as it is.
async fn for_the_profile_named(request: Request, next: Next) -> Response {
    if !is_api(request.uri().path()) || crate::auth::session_token(request.headers()).is_none() {
        return next.run(request).await;
    }
    let named = match request.headers().get(PROFILE) {
        Some(header) => header.to_str().ok().and_then(|v| v.parse().ok()).map(Some).ok_or(()),
        None => axum::extract::Query::<ProfileNamed>::try_from_uri(request.uri())
            .map(|query| query.0.for_profile)
            .map_err(|_| ()),
    };
    match named {
        Ok(Some(profile)) => crate::auth::asked_as(profile, next.run(request)).await,
        Ok(None) => next.run(request).await,
        Err(()) => ApiError::new(ErrorCode::BadRequest, "errors.unreadableRequest").into_response(),
    }
}

/// What a session whose account must change its password may still
/// reach: who it is, the password's change, signing in and out, switching
/// to the main profile, the account and its profiles to pick from with
/// their pictures, and what's public, the doorway's backdrop too. Streams
/// opened by their key take no session, so they aren't looked at either.
fn open_before_the_password(method: &Method, route: &str) -> bool {
    let reading = matches!(*method, Method::GET | Method::HEAD);
    route.starts_with("/api/v1/auth/")
        || matches!(route, "/api/v1/me" | "/api/v1/server" | "/api/v1/openapi.json" | "/api/v1/account/password")
        || matches!(route, "/api/v1/streams/{key}/{file}" | "/api/v1/cast/streams/{key}/{file}")
        || (reading
            && matches!(
                route,
                "/api/v1/account"
                    | "/api/v1/account/profiles"
                    | "/api/v1/profiles/{id}/picture"
                    | "/api/v1/server/sign-in-art"
            ))
}

/// What a session whose account must set two-step sign-in up may still
/// reach: what [`open_before_the_password`] opens, and setting it up, with
/// an app or a passkey.
fn open_before_two_step(method: &Method, route: &str) -> bool {
    open_before_the_password(method, route)
        || matches!(
            route,
            "/api/v1/account/two-step"
                | "/api/v1/account/two-step/app"
                | "/api/v1/account/passkeys/options"
                | "/api/v1/account/passkeys"
        )
}

/// Refuses the API to a session whose account must change its password
/// (accounts.md#passwords), but [`open_before_the_password`]: `forbidden`,
/// with `details.reason` `password_change_needed`; and then to one whose
/// account must set two-step sign-in up, now that it's required
/// (accounts.md#two-step-sign-in), but [`open_before_two_step`]: with
/// `two_step_setup_needed`. For a request that only
/// reads (`GET`, `HEAD`), the session found is the one the rest of the
/// request takes, so it's read once; one with a body reads it again once
/// the body is in, so a session ended while it came isn't acted on (a
/// password set for it meanwhile ended its other sessions already). A
/// request with an `Authorization` header takes no session; a token of such
/// an account (a Jellyfin app's) opens nothing until it's changed, as the
/// accounts find it. A session on another profile than the one the request
/// names ([`for_the_profile_named`]) goes no further, on any route.
async fn password_first(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let route = request.extensions().get::<MatchedPath>().map(|m| m.as_str().to_owned());
    let checked = route.as_deref().is_some_and(|r| is_api(r) && !open_before_the_password(request.method(), r));
    let read = checked || crate::auth::names_a_profile();
    let Some(token) = crate::auth::session_token(request.headers()).filter(|_| read).map(str::to_owned) else {
        return next.run(request).await;
    };
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    let setting_up = route.as_deref().is_some_and(|r| open_before_two_step(request.method(), r));
    match crate::auth::find(&state.accounts, &token).await {
        Ok(_) if crate::auth::switched_since() => ApiError::profile_switched().into_response(),
        Ok(Some(viewer)) if checked && viewer.password_change_needed => {
            crate::auth::error(AccountsError::Forbidden(Forbid::PasswordChangeNeeded))
        }
        Ok(Some(viewer)) if checked && viewer.two_step_setup_needed && !setting_up => {
            crate::auth::error(AccountsError::Forbidden(Forbid::TwoStepSetupNeeded))
        }
        Ok(found) if reads => crate::auth::with_found(&token, found, next.run(request)).await,
        Ok(_) => next.run(request).await,
        Err(err) => crate::auth::error(err),
    }
}

/// Says why a request's session opens nothing, when it ended without its
/// person signing out (accounts.md#sessions): the `unauthorized` that
/// asks to sign in first gets `details.reason` `server_restored` or
/// `two_step_required`, for the sign-in page to say. Asked only once a route answered so.
async fn why_signed_out(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let token =
        crate::auth::session_token(request.headers()).filter(|_| is_api(request.uri().path())).map(str::to_owned);
    let response = next.run(request).await;
    let sign_in_first = response.extensions().get::<ApiError>().is_some_and(|error| {
        error.code == ErrorCode::Unauthorized && error.details.is_none() && error.message.key() == "errors.signInFirst"
    });
    let Some(token) = token.filter(|_| sign_in_first) else { return response };
    match state.accounts.ended_why(&token).await {
        Ok(Some(Ended::ServerRestored)) => {
            ApiError::unauthorized().with_details(serde_json::json!({ "reason": "server_restored" })).into_response()
        }
        Ok(Some(Ended::TwoStepRequired)) => {
            ApiError::unauthorized().with_details(serde_json::json!({ "reason": "two_step_required" })).into_response()
        }
        Ok(None) => response,
        Err(err) => {
            tracing::warn!("can't read why a session ended: {err}");
            response
        }
    }
}

/// Puts the matched route's pattern on the request's span.
async fn record_route(request: Request, next: Next) -> Response {
    if let Some(route) = request.extensions().get::<MatchedPath>() {
        tracing::Span::current().record("route", route.as_str());
    }
    next.run(request).await
}

/// No route: the API's not-found, or else the web client's address.
async fn not_found(request: Request) -> Response {
    if is_api(request.uri().path()) { ApiError::not_found().into_response() } else { crate::web::serve(request).await }
}

async fn method_not_allowed(uri: Uri) -> Response {
    if is_api(uri.path()) {
        ApiError::new(ErrorCode::MethodNotAllowed, "errors.methodNotAllowed").into_response()
    } else {
        StatusCode::METHOD_NOT_ALLOWED.into_response()
    }
}

/// An API answer that isn't a success and isn't JSON came from axum itself
/// (a body over the limit, a query or body it couldn't read): it's given
/// the API's one shape, so clients can always decide by `code`.
pub(crate) fn in_the_error_shape(response: Response) -> Response {
    let status = response.status();
    let json =
        response.headers().get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"application/json"));
    if json || !(status.is_client_error() || status.is_server_error()) {
        return response;
    }
    let (code, message) = match status {
        StatusCode::PAYLOAD_TOO_LARGE => (ErrorCode::TooLarge, "errors.tooLarge"),
        StatusCode::UNPROCESSABLE_ENTITY => (ErrorCode::Invalid, "errors.fieldsFailed"),
        StatusCode::NOT_FOUND => (ErrorCode::NotFound, "errors.notFound"),
        StatusCode::METHOD_NOT_ALLOWED => (ErrorCode::MethodNotAllowed, "errors.methodNotAllowed"),
        StatusCode::SERVICE_UNAVAILABLE => (ErrorCode::Unavailable, "errors.cantAnswerNow"),
        status if status.is_client_error() => (ErrorCode::BadRequest, "errors.unreadableRequest"),
        _ => (ErrorCode::Internal, "errors.internal"),
    };
    // The status stays what it was, and headers such as `Allow` and
    // `Retry-After` stay too; the body and its type are the shape's.
    let (mut parts, _) = response.into_parts();
    let (shaped, body) = ApiError::new(code, message).into_response().into_parts();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.extend(shaped.headers);
    // The error, for its words in the request's language.
    parts.extensions.extend(shaped.extensions);
    Response::from_parts(parts, body)
}

/// Answers `503` for a request still running after the limit.
pub(crate) async fn time_limit(request: Request, next: Next) -> Response {
    limited(REQUEST_TIME_LIMIT, request, next).await
}

/// Asking to play's longer limit ([`PLAY_TIME_LIMIT`]).
pub(crate) async fn play_time_limit(request: Request, next: Next) -> Response {
    limited(PLAY_TIME_LIMIT, request, next).await
}

/// Casting's longer limit ([`crate::CAST_TIME_LIMIT`]).
pub(crate) async fn cast_time_limit(request: Request, next: Next) -> Response {
    limited(crate::CAST_TIME_LIMIT, request, next).await
}

async fn limited(limit: std::time::Duration, request: Request, next: Next) -> Response {
    match tokio::time::timeout(limit, next.run(request)).await {
        Ok(response) => response,
        Err(_) => ApiError::new(ErrorCode::Unavailable, "errors.tookTooLong").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use http_body_util::BodyExt;

    use super::*;

    #[tokio::test]
    async fn axums_own_errors_take_the_apis_shape() {
        let plain = Response::builder()
            .status(StatusCode::PAYLOAD_TOO_LARGE)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .header(header::RETRY_AFTER, "5")
            .body(Body::from("length limit exceeded"))
            .unwrap();
        let shaped = in_the_error_shape(plain);
        assert_eq!(shaped.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert_eq!(shaped.headers()[header::CONTENT_TYPE], "application/json");
        assert_eq!(shaped.headers()[header::RETRY_AFTER], "5", "other headers stay");
        let body = shaped.into_body().collect().await.unwrap().to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["code"], "too_large");

        let ok = in_the_error_shape(StatusCode::NO_CONTENT.into_response());
        assert_eq!(ok.status(), StatusCode::NO_CONTENT, "successes are left alone");
    }

    #[test]
    fn the_operations_opened_by_a_key_are_those_the_document_says() {
        let document: serde_json::Value = serde_json::from_str(&crate::openapi_json()).unwrap();
        let mut said = HashSet::new();
        for (path, operations) in document["paths"].as_object().unwrap() {
            for (method, operation) in operations.as_object().unwrap() {
                if operation["x-access"] == "key" {
                    said.insert((method.to_ascii_uppercase().parse().unwrap(), path.clone()));
                }
            }
        }
        let keyed = KeyedRoutes::of(&crate::routes().split_for_parts().1);
        assert!(keyed.has(&Method::POST, "/api/v1/automation/hooks/{connection}/{key}"), "{keyed:?}");
        assert_eq!(keyed, KeyedRoutes(said));
    }
}
