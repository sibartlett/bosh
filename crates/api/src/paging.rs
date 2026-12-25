//! Lists paged by keyset (api.md#listings): `limit` from 1 to 200, 50
//! unless asked; `next` names where a page ends, and is passed back as
//! `after` for the page after it. A place is the last item's id and the
//! keys it's sorted by, written as hex: nothing in it is a secret, and
//! nothing in it lets anyone see more, as every page is read with the
//! asker's own access, from the place given.

use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};

/// How many a page has unless `limit` says.
pub const PAGE: u32 = 50;
/// The most a page has.
pub(crate) const PAGE_AT_MOST: u32 = 200;
/// The longest place read, in characters: a path's keys make it long.
pub const AFTER_AT_MOST: usize = 16_384;

/// `limit` refused.
pub(crate) fn bad_limit() -> Response {
    ApiError::new(ErrorCode::BadRequest, "paging.badLimit").into_response()
}

/// `after` refused.
pub(crate) fn bad_after() -> Response {
    ApiError::new(ErrorCode::BadRequest, "paging.badAfter").into_response()
}

/// A page's query that can't be read: a `limit` that isn't a number, or
/// a parameter given twice.
pub(crate) fn bad_query() -> Response {
    ApiError::new(ErrorCode::BadRequest, "paging.badQuery").into_response()
}

/// The page's size: `limit`, 1 to 200, else 50.
pub fn limit(asked: Option<i64>) -> Result<u32, Box<Response>> {
    u32::try_from(asked.unwrap_or(PAGE.into()))
        .ok()
        .filter(|l| (1..=PAGE_AT_MOST).contains(l))
        .ok_or_else(|| Box::new(bad_limit()))
}

/// A place: the last item's id, then `key` (what it's sorted by), as hex.
pub fn write(id: Uuid, key: &str) -> String {
    let mut bytes = id.as_bytes().to_vec();
    bytes.extend_from_slice(key.as_bytes());
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A place as [`write`] writes it; `None` if it isn't one.
pub fn read(text: &str) -> Option<(Uuid, String)> {
    if !text.len().is_multiple_of(2) || text.len() > AFTER_AT_MOST {
        return None;
    }
    let bytes: Vec<u8> =
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect::<Option<_>>()?;
    let (id, key) = bytes.split_at_checked(16)?;
    Some((Uuid::from_slice(id).ok()?, String::from_utf8(key.to_vec()).ok()?))
}

/// A place whose keys are several, as JSON.
pub fn write_keys<T: Serialize>(id: Uuid, keys: &T) -> String {
    write(id, &serde_json::to_string(keys).unwrap_or_default())
}

/// A place as [`write_keys`] writes it, with keys of `T`'s shape; `None`
/// if it isn't one.
pub fn read_keys<T: DeserializeOwned>(text: &str) -> Option<(Uuid, T)> {
    let (id, keys) = read(text)?;
    Some((id, serde_json::from_str(&keys).ok()?))
}

/// `after` read as a place with keys of `T`'s shape: none when it isn't
/// sent, refused when it can't be read.
pub(crate) fn after<T: DeserializeOwned>(after: Option<&str>) -> Result<Option<(Uuid, T)>, Box<Response>> {
    match after {
        None => Ok(None),
        Some(text) => read_keys(text).map(Some).ok_or_else(|| Box::new(bad_after())),
    }
}
