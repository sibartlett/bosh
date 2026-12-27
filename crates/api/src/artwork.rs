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
use metadata::blobs::Served;
use metadata::picture::Format;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::error::{ApiError, ErrorCode};

/// The kinds of picture a work has (catalog.md#artwork).
pub(crate) const KINDS: &[&str] = &["poster", "backdrop", "logo", "thumb", "banner", "disc", "square"];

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
        Self { address: work_address(work, &picture), width: picture.width, height: picture.height, hash: picture.hash }
    }
}

/// A title logo's tone (catalog.md#artwork): a `light` one reads over dark
/// art; over it, a client shows the title as text in place of a `dark`
/// one.
#[derive(Serialize, ToSchema, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LogoTone {
    Light,
    Dark,
}

impl LogoTone {
    /// A tone as the catalog keeps it, if it's one.
    pub(crate) fn named(tone: Option<&str>) -> Option<Self> {
        tone.and_then(metadata::tone::Tone::named).map(|tone| match tone {
            metadata::tone::Tone::Light => Self::Light,
            metadata::tone::Tone::Dark => Self::Dark,
        })
    }
}

/// The three kinds of artwork on a movie or show page, read together.
pub(crate) struct TitlePictures {
    pub poster: Option<PictureInfo>,
    pub backdrop: Option<PictureInfo>,
    pub logo: Option<PictureInfo>,
    pub logo_tone: Option<LogoTone>,
}

impl TitlePictures {
    pub async fn read(catalog: &catalog::Catalog, work: Uuid) -> Result<Self, catalog::CatalogError> {
        let [mut posters, mut backdrops, mut logos] =
            catalog.chosen_pictures_of(&[work], ["poster", "backdrop", "logo"]).await?;
        let logo = logos.remove(&work);
        Ok(Self {
            poster: posters.remove(&work).map(|p| PictureInfo::new(work, p)),
            backdrop: backdrops.remove(&work).map(|p| PictureInfo::new(work, p)),
            logo_tone: logo.as_ref().and_then(|p| LogoTone::named(p.tone.as_deref())),
            logo: logo.map(|p| PictureInfo::new(work, p)),
        })
    }
}

/// Where `work`'s chosen `picture` is served, its hash keeping it fresh.
pub(crate) fn work_address(work: Uuid, picture: &Picture) -> String {
    format!("/api/v1/works/{work}/artwork/{}?v={}", picture.kind, picture.hash)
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

/// A single small backdrop for the sign-in card. No caller-selected work,
/// size or hash. Recheck the setting and every profile's limits on each request.
#[utoipa::path(
    get,
    path = "/server/sign-in-art",
    operation_id = "sign_in_art",
    tag = "server",
    responses(
        (status = 200, description = "The sign-in backdrop", content_type = "image/*", body = PictureBytes),
        (status = 204, description = "No public backdrop"),
    ),
    extensions(("x-access" = json!("public"))),
)]
pub(crate) async fn sign_in_art(State(state): State<AppState>) -> Response {
    let picture = match shared_backdrop(&state).await {
        Ok(picture) => picture,
        Err(err) => {
            tracing::error!("can't choose the sign-in page's backdrop: {err}");
            None
        }
    };
    let mut response = picture.unwrap_or_else(|| StatusCode::NO_CONTENT.into_response());
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// How wide the sign-in page's backdrop is, at most: it's blurred.
const SIGN_IN_ART: u32 = 320;

/// How many pictures are tried for it on a request, in case some can't be made small.
const SIGN_IN_ART_TRIES: usize = 4;

/// The picture `hash`, no wider than [`SIGN_IN_ART`]; none when it isn't
/// there, or is too large to be made smaller: the original isn't given to
/// people who haven't signed in.
async fn small(state: &AppState, hash: &str) -> Option<Response> {
    let ask = metadata::Ask { max_width: Some(SIGN_IN_ART), ..metadata::Ask::default() };
    match state.blobs.get()?.serve(hash, &ask, None).await {
        Ok(Served::Picture { bytes, format }) => {
            // A whole one is read as little as it can be, as this is asked for
            // at each request: its EXIF matters, which may turn it on its
            // side, only when one side is small enough and the other isn't.
            let (_, width, height) = metadata::picture::read(&bytes)?;
            if width.min(height) > SIGN_IN_ART {
                return None;
            }
            let bytes = if width.max(height) > SIGN_IN_ART {
                let read = tokio::task::spawn_blocking(move || {
                    metadata::resize::seen(&bytes).filter(|(_, width, _)| *width <= SIGN_IN_ART).map(|_| bytes)
                });
                read.await.ok().flatten()?
            } else {
                bytes
            };
            Some(answer(StatusCode::OK, &ask.etag(hash), "no-store", Some(format), Body::from(bytes)))
        }
        Ok(Served::NotModified | Served::Missing) => None,
        Err(err) => {
            tracing::error!(hash, "can't read a picture from the blob store: {err}");
            None
        }
    }
}

/// A backdrop every profile may see, the newest that can be made small; none
/// while artwork before sign-in is off.
async fn shared_backdrop(state: &AppState) -> Result<Option<Response>, Box<dyn std::error::Error + Send + Sync>> {
    if !state.accounts.sign_in_art().await? {
        return Ok(None);
    }
    let profiles = state.accounts.every_profile().await?;
    if profiles.is_empty() {
        return Ok(None);
    }
    let mut access = catalog::Access::everything();
    for profile in profiles {
        access = access.and(&state.seer.effective(profile, false).await?.access);
        if access.libraries() == Some(&[]) {
            return Ok(None);
        }
    }
    let mut tries = SIGN_IN_ART_TRIES;
    for library in state.catalog.libraries_seen(&access).await? {
        let recent = state.catalog.recently_added(&access, library.id, None, 24).await?;
        let ids: Vec<_> = recent.iter().map(|work| work.id).collect();
        let mut pictures = state.catalog.chosen_pictures(&ids, "backdrop").await?;
        for picture in ids.iter().filter_map(|id| pictures.remove(id)).filter(can_be_small) {
            if tries == 0 {
                return Ok(None);
            }
            tries -= 1;
            if let Some(picture) = small(state, &picture.hash).await {
                return Ok(Some(picture));
            }
        }
    }
    Ok(None)
}

/// Whether a picture is within what's resized, as far as its size is known.
fn can_be_small(picture: &Picture) -> bool {
    let pixels = |side: Option<i64>| side.and_then(|side| u64::try_from(side).ok()).unwrap_or(0);
    pixels(picture.width).saturating_mul(pixels(picture.height)) <= metadata::resize::MAX_PIXELS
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

/// The picture in the blob store as `hash`, as wide as `asked` asks, as
/// [`metadata::Blobs::serve`] serves pictures: kept a year when asked for
/// with its hash, else checked each time by its `ETag`. One gone from the
/// store, or damaged there, is fetched again.
pub(crate) async fn serve_blob(state: &AppState, headers: &HeaderMap, hash: &str, asked: &PictureQuery) -> Response {
    let Some(blobs) = state.blobs.get() else {
        return ApiError::not_found().into_response();
    };
    let ask = metadata::Ask { max_width: asked.width(), ..metadata::Ask::default() };
    let etag = ask.etag(hash);
    let cache = metadata::blobs::cache_control(asked.v.as_deref() == Some(hash));
    let values = headers.get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok());
    match blobs.serve(hash, &ask, values).await {
        Ok(Served::NotModified) => answer(StatusCode::NOT_MODIFIED, &etag, cache, None, Body::empty()),
        Ok(Served::Picture { bytes, format }) => answer(StatusCode::OK, &etag, cache, Some(format), Body::from(bytes)),
        Ok(Served::Missing) => ApiError::not_found().into_response(),
        Err(err) => {
            tracing::error!(hash, "can't read a picture from the blob store: {err}");
            ApiError::new(ErrorCode::Internal, "errors.internal").into_response()
        }
    }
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
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(metadata::blobs::SANDBOX));
    response
}
