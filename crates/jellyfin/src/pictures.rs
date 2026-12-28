//! Pictures as Jellyfin's apps ask for them (jellyfin.md#pictures): the
//! size from `maxWidth`, `maxHeight`, `fillWidth`, `fillHeight`, `width`
//! and `height`, each a bound; `quality`, `format` and `blur`; resized by
//! [`metadata::Resizer`]. `cropWhitespace`, `backgroundColor`,
//! `foregroundLayer`, `percentPlayed`, `unplayedCount` and
//! `addPlayedIndicator` are taken and left alone.
//!
//! Served as the API serves pictures ([`metadata::Blobs::serve`]): asked
//! for with its current `tag`, a picture is kept a year, as a changed
//! picture has a new tag; without, it's checked each time. Its `ETag` names
//! the picture and what was asked of it, so an app that has it is answered
//! `304`; and one gone from the blob store is fetched again. Every answer
//! here carries the sandbox's `Content-Security-Policy` already
//! (jellyfin.md#reaching-it).

use axum::body::Body as HttpBody;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use metadata::blobs::Served;
use metadata::{Ask, Made, Want};

use crate::client::Q;
use crate::{JfError, JfResult};

/// A picture with no tag of its own to check is kept a day.
const UNTAGGED: &str = "private, max-age=86400";

/// A picture with no tag of its own to check (a channel's logo), made as
/// `q` asks, kept a day as before; `content_type` is the stored picture's.
pub(crate) async fn untagged(
    resizer: Option<&metadata::Resizer>,
    bytes: Vec<u8>,
    content_type: &'static str,
    q: &Q,
) -> JfResult<Response> {
    let made = match resizer {
        Some(resizer) => resizer.bytes(bytes, &ask(q)).await.map_err(|err| {
            tracing::error!("a picture can't be made: {err}");
            JfError::Internal
        })?,
        None => Made { bytes, format: None, variant: None },
    };
    let content_type = made.format.map_or(content_type, |f| f.content_type());
    let mut response = HttpBody::from(made.bytes).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(UNTAGGED));
    Ok(response)
}

/// What `q` asks of a picture.
pub(crate) fn ask(q: &Q) -> Ask {
    // Whole pixels; some apps send `600.0`.
    let n = |name: &str| {
        let v = q.get(name)?;
        v.parse::<u32>().ok().or_else(|| {
            let v = v.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)?;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            Some(v.min(f64::from(u32::MAX)).round() as u32)
        })
    };
    let bounds = ["width", "height", "maxWidth", "maxHeight"].map(n);
    let [width, height, max_width, max_height] = bounds;
    Ask {
        exact: bounds.into_iter().flatten().any(|v| v > 0),
        width,
        height,
        max_width,
        max_height,
        fill_width: n("fillWidth"),
        fill_height: n("fillHeight"),
        quality: n("quality"),
        format: q.get("format").map_or(Want::Any, Want::named),
        blur: n("blur"),
    }
}

/// A picture asked for, by the source's tag (`source`, its hash or another
/// tag of its bytes) and whether it was asked for by the tag it has now.
pub(crate) struct Asked<'a> {
    pub(crate) ask: Ask,
    pub(crate) source: &'a str,
    pub(crate) tagged: bool,
    pub(crate) headers: &'a HeaderMap,
}

impl Asked<'_> {
    fn etag(&self) -> String {
        self.ask.etag(self.source)
    }

    /// `304` when the app has it already: nothing need be read.
    pub(crate) fn unchanged(&self) -> Option<Response> {
        let etag = self.etag();
        let values = self.headers.get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok());
        metadata::unchanged(values, &etag).then(|| self.answer(StatusCode::NOT_MODIFIED, None, HttpBody::empty()))
    }

    /// The blob `source` from the store, as [`metadata::Blobs::serve`]
    /// serves it.
    pub(crate) async fn served(&self, blobs: &metadata::Blobs) -> JfResult<Response> {
        let values = self.headers.get_all(header::IF_NONE_MATCH).iter().filter_map(|v| v.to_str().ok());
        match blobs.serve(self.source, &self.ask, values).await {
            Ok(Served::NotModified) => Ok(self.answer(StatusCode::NOT_MODIFIED, None, HttpBody::empty())),
            Ok(Served::Picture { bytes, format }) => {
                Ok(self.answer(StatusCode::OK, Some(format.content_type()), HttpBody::from(bytes)))
            }
            Ok(Served::Missing) => Err(JfError::NotFound),
            Err(err) => {
                tracing::error!(hash = self.source, "can't read a picture from the blob store: {err}");
                Err(JfError::Internal)
            }
        }
    }

    /// A picture whose type is known otherwise (a profile's), made.
    pub(crate) fn served_as(&self, made: Made, content_type: &'static str) -> Response {
        let content_type = made.format.map_or(content_type, |f| f.content_type());
        self.answer(StatusCode::OK, Some(content_type), HttpBody::from(made.bytes))
    }

    fn answer(&self, status: StatusCode, content_type: Option<&'static str>, body: HttpBody) -> Response {
        let mut response = (status, body).into_response();
        let headers = response.headers_mut();
        if let Some(content_type) = content_type {
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
        }
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(metadata::blobs::cache_control(self.tagged)));
        if let Ok(etag) = HeaderValue::from_str(&self.etag()) {
            headers.insert(header::ETAG, etag);
        }
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_read_as_apps_send_them() {
        let q = Q::from_pairs(&[
            ("MaxWidth", "600"),
            ("fillHeight", "396.0"),
            ("quality", "96"),
            ("format", "Png"),
            ("blur", ""),
            ("width", "-3"),
        ]);
        let ask = ask(&q);
        assert_eq!(ask.max_width, Some(600));
        assert_eq!(ask.fill_height, Some(396));
        assert_eq!(ask.quality, Some(96));
        assert_eq!(ask.format, Want::Png);
        assert_eq!((ask.blur, ask.width), (None, None));
    }
}
