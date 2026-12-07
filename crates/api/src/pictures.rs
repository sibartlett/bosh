//! Pictures administrators add to choose as a collection's or a box set's
//! artwork (DESIGN.md, "Choosing a collection's artwork"): uploaded from
//! their computer, or fetched from a link, into the blob store, then chosen
//! by their hash. Chosen, they're uploads, so in every backup
//! (ops.md#backups); one never chosen is left in the blob store.
//!
//! Also what serves a collection's or a box set's cover as a viewer sees it
//! ([`serve_cover`]): a picture of its own or a work's, or one composed of
//! its cover works' posters, made when first asked for
//! (catalog.md#a-collections-cover).

use axum::Json;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use catalog::{Cover, Picture};
use metadata::picture::Format;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::AppState;
use crate::artwork::{PictureInfo, PictureQuery, serve_blob};
use crate::error::{ApiError, ErrorCode};
use crate::libraries::manager;

/// The most a picture uploaded may weigh: as a picture brought from Plex.
pub(crate) const UPLOAD_AT_MOST: usize = 20 * 1024 * 1024;

/// A picture added, to choose by its hash.
#[derive(Serialize, ToSchema)]
pub(crate) struct AddedPicture {
    /// Its SHA-256: what a choice names.
    hash: String,
    /// Where to see it (administrators).
    address: String,
    width: u32,
    height: u32,
}

impl AddedPicture {
    fn new(hash: String, width: u32, height: u32) -> Self {
        Self { address: format!("/api/v1/artwork/pictures/{hash}?v={hash}"), hash, width, height }
    }
}

/// A picture on the web, to fetch.
#[derive(Deserialize, ToSchema)]
pub(crate) struct PictureLink {
    /// Its address: `http` or `https`, on the public internet.
    url: String,
}

/// Where a cover is served for its owner: `/api/v1/collections/{id}` or
/// `/api/v1/box-sets/{id}`, its picture of `kind`, as a listing gives it.
/// A work's picture is the work's own address.
pub(crate) fn cover_info(owner: &str, kind: &str, cover: Cover) -> PictureInfo {
    match cover {
        Cover::Work(work, picture) => PictureInfo::new(work, picture),
        Cover::Own(picture) => {
            let address = format!("{owner}/artwork/{kind}?v={}", picture.hash);
            PictureInfo::at(address, picture)
        }
        Cover::Composed(composed) => {
            let address = format!("{owner}/artwork/{kind}?v={}", composed.key);
            let picture = Picture {
                kind: kind.to_owned(),
                hash: composed.key,
                width: Some(i64::from(metadata::cover::WIDTH)),
                height: Some(i64::from(metadata::cover::HEIGHT)),
            };
            PictureInfo::at(address, picture)
        }
    }
}

/// `cover`, as `asked`: a picture as it's stored, or a composed one, made
/// now if it isn't yet. One asked for by its key (`v`) is kept a year, as
/// a picture asked for by its hash is.
pub(crate) async fn serve_cover(
    state: &AppState,
    headers: &HeaderMap,
    cover: Option<Cover>,
    asked: PictureQuery,
) -> Response {
    match cover {
        None => ApiError::not_found().into_response(),
        Some(Cover::Own(picture) | Cover::Work(_, picture)) => serve_blob(state, headers, &picture.hash, &asked).await,
        Some(Cover::Composed(composed)) => {
            serve_composed(state, headers, &composed.key, &composed.posters, asked).await
        }
    }
}

async fn serve_composed(
    state: &AppState,
    headers: &HeaderMap,
    key: &str,
    posters: &[String],
    asked: PictureQuery,
) -> Response {
    let Some(blobs) = state.blobs.get() else { return ApiError::not_found().into_response() };
    match metadata::cover::picture(&state.catalog, blobs, key, posters).await {
        Ok(Some(hash)) => {
            let v = (asked.v.as_deref() == Some(key)).then(|| hash.clone());
            serve_blob(state, headers, &hash, &PictureQuery { v, ..asked }).await
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(err) => {
            tracing::error!("a cover can't be made: {err}");
            ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
        }
    }
}

/// Adds a picture uploaded from the administrator's computer: a JPEG, PNG
/// or WebP of up to 20 MiB, as the request's body. It's chosen by its hash.
#[utoipa::path(
    post,
    path = "/artwork/pictures",
    operation_id = "add_picture",
    tag = "libraries",
    request_body(content = crate::artwork::PictureBytes, content_type = "image/*"),
    responses(
        (status = 200, description = "Added", body = AddedPicture),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 413, description = "Larger than 20 MiB"),
        (status = 422, description = "It isn't a JPEG, PNG or WebP that can be read", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add(State(state): State<AppState>, request: axum::extract::Request) -> Response {
    // Who's asking first: the body is read only for an administrator.
    if let Err(response) = manager(&state, request.headers()).await {
        return *response;
    }
    let bytes = match axum::body::to_bytes(request.into_body(), UPLOAD_AT_MOST).await {
        Ok(body) => body.to_vec(),
        Err(err) if too_large(&err) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        // Cut off as it came, say: not a picture that can be read.
        Err(_) => return ApiError::invalid("picture", "artwork.notAPicture").into_response(),
    };
    let (bytes, seen) = match tokio::task::spawn_blocking(move || {
        let seen = metadata::resize::seen(&bytes);
        (bytes, seen)
    })
    .await
    {
        Ok(read) => read,
        Err(_) => return ApiError::new(ErrorCode::Internal, "errors.internal").into_response(),
    };
    let Some((Format::Jpeg | Format::Png | Format::Webp, width, height)) = seen else {
        return ApiError::invalid("picture", "artwork.notAPicture").into_response();
    };
    let Some(blobs) = state.blobs.get() else {
        return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
    };
    match blobs.put(bytes).await {
        Ok(hash) => Json(AddedPicture::new(hash, width, height)).into_response(),
        Err(err) => {
            tracing::error!("a picture uploaded can't be kept: {err}");
            ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
        }
    }
}

/// Whether reading a body stopped at its limit, rather than failing.
fn too_large(err: &axum::Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(err) = source {
        if err.is::<http_body_util::LengthLimitError>() {
            return true;
        }
        source = err.source();
    }
    false
}

/// Fetches a picture from a link, from the public internet only, and adds
/// it: the server keeps its own copy, so it stays if the link goes. It's
/// chosen by its hash.
#[utoipa::path(
    post,
    path = "/artwork/pictures/link",
    operation_id = "add_picture_from_link",
    tag = "libraries",
    request_body = PictureLink,
    responses(
        (status = 200, description = "Fetched and added", body = AddedPicture),
        (status = 400, description = "The body isn't a link", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 422, description = "The link isn't a picture that can be fetched and read", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn add_from_link(
    State(state): State<AppState>,
    headers: HeaderMap,
    request: Result<Json<PictureLink>, JsonRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Json(request)) = request else {
        return ApiError::new(ErrorCode::BadRequest, "artwork.notALink").into_response();
    };
    let url = request.url.trim();
    let web = url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some());
    if !web || url.len() > 2048 {
        return ApiError::invalid("url", "artwork.notAPicture").into_response();
    }
    let Some(fetcher) = state.fetcher.get() else {
        return ApiError::invalid("url", "artwork.notAPicture").into_response();
    };
    match fetcher.fetch_now(url).await {
        Ok((hash, width, height)) => Json(AddedPicture::new(hash, width, height)).into_response(),
        Err(why) => {
            tracing::info!("a picture from a link can't be fetched: {why}");
            ApiError::invalid("url", "artwork.notAPicture").into_response()
        }
    }
}

/// A picture in the blob store, by its hash: one just added, to see before
/// it's chosen. Administrators only.
#[utoipa::path(
    get,
    path = "/artwork/pictures/{hash}",
    operation_id = "get_picture",
    tag = "libraries",
    params(("hash" = String, Path, description = "The picture's SHA-256"), PictureQuery),
    responses(
        (status = 200, description = "The picture", content_type = "image/*", body = crate::artwork::PictureBytes),
        (status = 304, description = "The picture is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such picture", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    hash: Result<Path<String>, PathRejection>,
    query: Result<Query<PictureQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(hash)) = hash else { return ApiError::not_found().into_response() };
    if !metadata::blobs::is_hash(&hash) {
        return ApiError::not_found().into_response();
    }
    serve_blob(&state, &headers, &hash, &PictureQuery::of(query)).await
}

/// A cover composed by the server, by its key: the automatic cover an
/// administrator chooses from. Administrators only.
#[utoipa::path(
    get,
    path = "/artwork/covers/{key}",
    operation_id = "get_composed_cover",
    tag = "libraries",
    params(("key" = String, Path, description = "The cover's key, as a choice gives it"), PictureQuery),
    responses(
        (status = 200, description = "The cover", content_type = "image/jpeg", body = crate::artwork::PictureBytes),
        (status = 304, description = "The picture is the one the client has"),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator", body = ApiError),
        (status = 404, description = "There's no such cover", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn cover(
    State(state): State<AppState>,
    headers: HeaderMap,
    key: Result<Path<String>, PathRejection>,
    query: Result<Query<PictureQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = manager(&state, &headers).await {
        return *response;
    }
    let Ok(Path(key)) = key else { return ApiError::not_found().into_response() };
    let posters = match state.catalog.composed_cover(&key).await {
        Ok(Some((posters, _))) => posters,
        Ok(None) => return ApiError::not_found().into_response(),
        Err(err) => {
            tracing::error!("a cover can't be read: {err}");
            return ApiError::new(ErrorCode::Internal, "errors.internal").into_response();
        }
    };
    serve_composed(&state, &headers, &key, &posters, PictureQuery::of(query)).await
}

/// Where an administrator sees a picture by its hash.
pub(crate) fn admin_info(picture: Picture) -> PictureInfo {
    PictureInfo::at(format!("/api/v1/artwork/pictures/{}?v={}", picture.hash, picture.hash), picture)
}

/// Where an administrator sees a composed cover.
pub(crate) fn cover_admin_info(composed: &catalog::ComposedCover, kind: &str) -> PictureInfo {
    let picture = Picture {
        kind: kind.to_owned(),
        hash: composed.key.clone(),
        width: Some(i64::from(metadata::cover::WIDTH)),
        height: Some(i64::from(metadata::cover::HEIGHT)),
    };
    PictureInfo::at(format!("/api/v1/artwork/covers/{}?v={}", composed.key, composed.key), picture)
}

/// A choice of a collection's or a box set's poster or backdrop.
#[derive(Deserialize, ToSchema, Debug, Clone, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum ArtworkPick {
    /// As the server makes it: the cover composed from its first films, or
    /// its first film's backdrop.
    Automatic,
    /// No backdrop: the plain head.
    None,
    /// A box set's own from TMDB.
    Tmdb,
    /// The one a move from Plex brought (a collection's).
    Plex,
    /// One of its films' pictures.
    Work { work: uuid::Uuid },
    /// A picture added (uploaded, or fetched from a link), by its hash.
    Picture {
        picture: String,
        /// Fetched from a link, rather than uploaded.
        #[serde(default)]
        link: bool,
    },
}

/// The picture `hash` added, if it's in the blob store and one that can be
/// read: its size.
pub(crate) async fn added(state: &AppState, hash: &str) -> Option<(i64, i64)> {
    if !metadata::blobs::is_hash(hash) {
        return None;
    }
    let bytes = state.blobs.get()?.read(hash).await.ok().flatten()?;
    let seen = tokio::task::spawn_blocking(move || metadata::resize::seen(&bytes)).await.ok().flatten()?;
    Some((i64::from(seen.1), i64::from(seen.2)))
}
