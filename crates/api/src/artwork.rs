//! Works' pictures (catalog.md#artwork, api.md#media-addresses): the chosen
//! picture of a kind, from the blob store, as it was fetched.
//!
//! A listing gives each picture's address with its hash in it; the picture
//! at an address with the hash it has now is cached for a year, as a
//! changed picture has a new hash and so a new address. Without it, or with
//! an old one, the answer is checked each time by its `ETag`.
//!
//! Asked for with a `width`, a picture is made no wider than that, rounded
//! up to one of a few widths and never larger than it is
//! ([`metadata::resize`]); its `ETag` names the width asked for too.
//!
//! Not yet: keyed addresses (until then a picture needs the session's
//! cookie, as an `<img>` sends it).

use axum::body::Body;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use catalog::Picture;
use jobs::Class;
use metadata::picture::Format;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};

/// The kinds of picture a work has (catalog.md#artwork).
pub(crate) const KINDS: &[&str] = &["poster", "backdrop", "logo", "thumb", "banner", "disc", "square"];
/// How long a picture at an address with its hash is kept.
pub(crate) const IMMUTABLE: &str = "private, max-age=31536000, immutable";
/// A picture asked for without its hash is checked each time.
const CHECKED: &str = "private, no-cache";

/// A picture, as a listing gives it.
#[derive(Serialize, ToSchema, Clone)]
pub(crate) struct PictureInfo {
    /// Where to fetch it.
    address: String,
    width: Option<i64>,
    height: Option<i64>,
    /// Its SHA-256: a changed picture has a new one.
    hash: String,
}

impl PictureInfo {
    /// `picture`, served at `address`.
    pub(crate) fn at(address: String, picture: Picture) -> Self {
        Self { address, width: picture.width, height: picture.height, hash: picture.hash }
    }

    pub(crate) fn new(work: Uuid, picture: Picture) -> Self {
        Self {
            address: format!("/api/v1/works/{work}/artwork/{}?v={}", picture.kind, picture.hash),
            width: picture.width,
            height: picture.height,
            hash: picture.hash,
        }
    }
}

/// A picture's bytes, as the OpenAPI document describes them.
#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub(crate) struct PictureBytes(#[allow(dead_code)] Vec<u8>);

#[derive(Deserialize, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub(crate) struct PictureQuery {
    /// The picture's hash, as its address has it.
    pub(crate) v: Option<String>,
    /// The most pixels wide to make it: rounded up to one of a few widths,
    /// and never wider than the picture is. One that isn't a whole number
    /// of pixels is none, the picture served as it is.
    #[param(value_type = Option<u32>, minimum = 1)]
    pub(crate) width: Option<String>,
}

impl PictureQuery {
    /// The query asked, or none if it can't be read.
    pub(crate) fn of(query: Result<Query<Self>, QueryRejection>) -> Self {
        query.map(|Query(q)| q).unwrap_or_default()
    }

    /// The width asked for, if it's one.
    fn width(&self) -> Option<u32> {
        self.width.as_deref()?.parse().ok()
    }
}

/// A work's chosen picture of a kind: `poster`, `backdrop`, `logo`,
/// `thumb`, `banner`, `disc` or `square`. Served as it was fetched (a JPEG,
/// PNG, WebP or GIF), or made smaller as `width` asks: a JPEG, or a PNG for
/// a picture with see-through parts.
#[utoipa::path(
    get,
    path = "/works/{id}/artwork/{kind}",
    operation_id = "get_work_artwork",
    tag = "libraries",
    params(
        ("id" = Uuid, Path, description = "The work's id"),
        ("kind" = String, Path, description = "The picture's kind"),
        PictureQuery,
    ),
    responses(
        (status = 200, description = "The picture", content_type = "image/*", body = PictureBytes),
        (status = 304, description = "The picture is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 404, description = "There's no such work, or it has no picture of that kind yet", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    query: Result<Query<PictureQuery>, QueryRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Path((work, kind))) = path else {
        return ApiError::not_found().into_response();
    };
    if !KINDS.contains(&kind.as_str()) {
        return ApiError::not_found().into_response();
    }
    if let Err(response) = crate::profile_limits::seen(&state, &viewer, work).await {
        return *response;
    }
    let asked = PictureQuery::of(query);
    let picture = match state.catalog.chosen_picture(work, &kind).await {
        Ok(Some(picture)) => picture,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => {
            tracing::error!(%work, "can't read a work's picture: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
        }
    };
    serve_blob(&state, &headers, &picture.hash, &asked).await
}

/// The picture in the blob store as `hash`, as wide as `asked` asks: cached
/// for a year when asked for with its hash, else checked each time by its
/// `ETag`. One gone from the store, or damaged there, is fetched again.
pub(crate) async fn serve_blob(state: &AppState, headers: &HeaderMap, hash: &str, asked: &PictureQuery) -> Response {
    let Some(blobs) = state.blobs.get() else {
        return ApiError::not_found().into_response();
    };
    let ask = metadata::Ask { max_width: asked.width(), ..metadata::Ask::default() };
    let etag = ask.etag(hash);
    let cache = if asked.v.as_deref() == Some(hash) { IMMUTABLE } else { CHECKED };
    let values = headers.get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok());
    if metadata::unchanged(values, &etag) {
        return answer(StatusCode::NOT_MODIFIED, &etag, cache, None, Body::empty());
    }
    let made = match blobs.made(hash, &ask).await {
        Ok(Some(made)) => made,
        Ok(None) => {
            missing(state, hash).await;
            return ApiError::not_found().into_response();
        }
        Err(err) => {
            tracing::error!(hash, "can't read a picture from the blob store: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
        }
    };
    // Only what its own bytes say it is: never what a server once said. One
    // that isn't a picture was damaged in the data folder.
    let Some(format) = made.format else {
        tracing::error!(hash, "a blob isn't a picture: it's fetched again");
        missing(state, hash).await;
        return ApiError::not_found().into_response();
    };
    answer(StatusCode::OK, &etag, cache, Some(format), Body::from(made.bytes))
}

pub(crate) fn answer(
    status: StatusCode,
    etag: &str,
    cache: &'static str,
    format: Option<Format>,
    body: Body,
) -> Response {
    let mut response = (status, body).into_response();
    let headers = response.headers_mut();
    if let Ok(etag) = HeaderValue::from_str(etag) {
        headers.insert(header::ETAG, etag);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    if let Some(format) = format {
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(format.content_type()));
    }
    // A picture opened by itself runs nothing.
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'none'; sandbox"));
    response
}

/// A blob gone from the data folder, or damaged there (ops.md#restoring):
/// the pictures that refer to it are fetched again, and those beside files
/// read again by a scan of their locations. A repair of the server's own
/// state, not a change anyone asked for, so a `GET` may make it.
async fn missing(state: &AppState, hash: &str) {
    match state.catalog.blob_missing(hash).await {
        Ok(missing) => {
            // A provider's picture is chosen meanwhile, and may need
            // fetching too.
            if missing.works > 0
                && let Err(err) = metadata::artwork::queue(&state.jobs, Class::New).await
            {
                tracing::warn!("fetching pictures can't be queued: {err}");
            }
            if let Err(err) = scan::queue(&state.jobs, &missing.to_scan, Class::New).await {
                tracing::warn!("scans can't be queued: {err}");
            }
        }
        Err(err) => tracing::error!(hash, "a missing blob can't be recorded: {err}"),
    }
}
