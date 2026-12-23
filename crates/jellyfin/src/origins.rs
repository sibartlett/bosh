//! Pages on other origins ([jellyfin.md](../../../specs/jellyfin.md#other-origins)):
//! a Google Cast receiver is a web page of its own maker's, so it reads
//! this API, its streams, subtitles and pictures across origins.
//!
//! Any origin is answered, as what opens a route here is the token or the
//! keyed address a request carries, never a cookie: nothing here may send
//! `Access-Control-Allow-Credentials`.

use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::client::is_app_header;

/// What a page may send besides an app's headers ([`is_app_header`]). The
/// `Accept` and language ones are asked for only when they're long or hold
/// characters such as quotes.
const HEADERS: &[&str] = &["content-type", "range", "accept", "accept-language", "content-language"];
/// The methods this API's routes take.
const METHODS: &str = "GET, HEAD, POST, DELETE";
/// What a page may read besides the body, as the server's own keyed
/// addresses let it (`api::play::keyed_cors`).
const EXPOSED: &str = "content-length, content-range, accept-ranges";
/// How long a browser may keep a preflight's answer, in seconds: the
/// longest Chrome, which receivers run in, keeps one.
const KEPT_S: &str = "7200";

/// Whether a request is a browser asking first (a CORS preflight).
fn is_preflight(method: &Method, headers: &HeaderMap) -> bool {
    method == Method::OPTIONS
        && headers.contains_key(header::ORIGIN)
        && headers.contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
}

/// The headers a preflight asks to send, in lowercase.
fn asked_for(headers: &HeaderMap) -> impl Iterator<Item = String> {
    let names = headers.get(header::ACCESS_CONTROL_REQUEST_HEADERS).and_then(|names| names.to_str().ok());
    names.unwrap_or_default().split(',').map(|name| name.trim().to_ascii_lowercase())
}

/// Whether a request is a browser asking first for one with an app's
/// header: the preflight itself never carries the header or the token, so
/// this is all that tells whose a path both APIs may have is.
pub(crate) fn asks_for_an_app(method: &Method, headers: &HeaderMap) -> bool {
    is_preflight(method, headers) && asked_for(headers).any(|name| is_app_header(&name))
}

/// Answers any origin, and a browser asking first without a token, as it
/// never sends one.
pub(crate) async fn any_origin(request: Request, next: Next) -> Response {
    let any = [(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")];
    if !is_preflight(request.method(), request.headers()) {
        let exposed = [(header::ACCESS_CONTROL_EXPOSE_HEADERS, EXPOSED)];
        return (any, exposed, next.run(request).await).into_response();
    }
    // Those asked for, not `*`, which leaves `Authorization` out and would
    // let a page send headers proxies give a meaning.
    let headers: Vec<String> =
        asked_for(request.headers()).filter(|name| is_app_header(name) || HEADERS.contains(&name.as_str())).collect();
    let allowed = [
        (header::ACCESS_CONTROL_ALLOW_METHODS, METHODS),
        (header::ACCESS_CONTROL_ALLOW_HEADERS, &headers.join(", ")),
        (header::ACCESS_CONTROL_MAX_AGE, KEPT_S),
    ];
    (StatusCode::NO_CONTENT, any, allowed).into_response()
}
