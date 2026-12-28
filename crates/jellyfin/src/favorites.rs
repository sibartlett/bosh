//! Favorites, likes and an item's user data (jellyfin.md#watch-state), by
//! the catalog's paths for My List and ratings, so a favorite here is in
//! My List in the web client and the other way round:
//!
//! - `/UserFavoriteItems/{id}` (and `/Users/{user}/FavoriteItems/{id}`):
//!   `POST` puts the work in My List, `DELETE` takes it out.
//! - `/UserItems/{id}/Rating` (and `/Users/{user}/Items/{id}/Rating`):
//!   `POST ?likes=true` rates it 10, `?likes=false` 1; `DELETE` clears it.
//! - `/UserItems/{id}/UserData` (and `/Users/{user}/Items/{id}/UserData`):
//!   `GET` reads it, `POST` sets `IsFavorite`, `Played`, `Likes` and
//!   `Rating`, `PlayCount`, and syncs the last played date and playback position.
//!
//! A favorite outside My List (a season or episode) stays on the item.

use axum::Json;
use axum::Router;
use axum::extract::rejection::JsonRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use catalog::{ItemPatch as Change, ItemUpdate};
use serde::de::{Error, MapAccess, Visitor};
use serde_json::Value;

use crate::client::Q;
use crate::erased::{erased, post};
use crate::items::{DISLIKE, LIKE, UserData};
use crate::watched::ItemPath;
use crate::{Caller, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userfavoriteitems/{id}", post(favorite).delete(erased(unfavorite)))
        .route("/users/{user}/favoriteitems/{id}", post(favorite).delete(erased(unfavorite)))
        .route("/useritems/{id}/rating", post(rate).delete(erased(unrate)))
        .route("/users/{user}/items/{id}/rating", post(rate).delete(erased(unrate)))
        .route("/useritems/{id}/userdata", post(set_data).get(erased(get_data)))
        .route("/users/{user}/items/{id}/userdata", post(set_data).get(erased(get_data)))
}

async fn favorite(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
) -> JfResult<Json<UserData>> {
    let caller = path.target(&jellyfin, caller, &q).await?;
    change(&jellyfin, &caller, &path.id, Change { favorite: Some(true), ..Change::default() }).await
}

async fn unfavorite(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
) -> JfResult<Json<UserData>> {
    let caller = path.target(&jellyfin, caller, &q).await?;
    change(&jellyfin, &caller, &path.id, Change { favorite: Some(false), ..Change::default() }).await
}

/// A like as a rating: 10 for a like, 1 for a dislike (jellyfin.md, Rating).
fn liked(q: &Q) -> JfResult<Change> {
    let likes = q
        .get("likes")
        .and_then(|s| s.trim().to_ascii_lowercase().parse::<bool>().ok())
        .ok_or(JfError::BadRequest("jellyfin.notALike"))?;
    Ok(Change { rating: Some(Some(if likes { LIKE } else { DISLIKE })), ..Change::default() })
}

async fn rate(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
) -> JfResult<Json<UserData>> {
    let caller = path.target(&jellyfin, caller, &q).await?;
    change(&jellyfin, &caller, &path.id, liked(&q)?).await
}

async fn unrate(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
) -> JfResult<Json<UserData>> {
    let caller = path.target(&jellyfin, caller, &q).await?;
    change(&jellyfin, &caller, &path.id, Change { rating: Some(None), ..Change::default() }).await
}

/// Read every occurrence, including repeated keys in different cases.
/// Converting to a JSON object first would discard earlier invalid values.
struct ItemData(JfResult<Change>);

impl<'de> serde::Deserialize<'de> for ItemData {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(DataFields)
    }
}

struct DataFields;

impl<'de> Visitor<'de> for DataFields {
    type Value = ItemData;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("userDataDto")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<ItemData, M::Error> {
        let mut patch = Change::default();
        let mut likes = None;
        let mut invalid_field = None;
        // The last occurrence wins. A final null cancels a previous
        // assignment to that field without clearing the stored value.
        while let Some((mut key, value)) = map.next_entry::<String, Option<Value>>()? {
            let invalid = || M::Error::custom("userDataDto");
            let flag = |v: Value| v.as_bool().ok_or_else(invalid);
            let integer = |v: Value| v.as_i64().or_else(|| v.as_str()?.parse().ok()).ok_or_else(invalid);
            let count = |v| i32::try_from(integer(v)?).map_err(|_| invalid());
            let number = |v: Value| v.as_f64().or_else(|| v.as_str()?.parse().ok()).ok_or_else(invalid);
            let date = |v: Value| v.as_str().and_then(crate::watched::json_date).ok_or_else(invalid);
            key.make_ascii_lowercase();
            match key.as_str() {
                "isfavorite" => patch.favorite = value.map(flag).transpose()?,
                "played" => patch.played = value.map(flag).transpose()?,
                "likes" => likes = value.map(flag).transpose()?.map(|liked| if liked { LIKE } else { DISLIKE }),
                "playcount" => patch.count = value.map(count).transpose()?,
                "playbackpositionticks" => patch.position_ticks = value.map(integer).transpose()?,
                "lastplayeddate" => patch.date_ticks = value.map(date).transpose()?,
                "rating" => patch.rating = value.map(number).transpose()?.map(Some),
                // Jellyfin binds these fields but doesn't save them.
                "unplayeditemcount" => {
                    value.map(count).transpose()?;
                }
                "playedpercentage" => {
                    value.map(number).transpose()?;
                }
                // The two text fields accept scalar values. Use only
                // known field names in errors, never an input key.
                "key" | "itemid" if matches!(value, Some(Value::Array(_) | Value::Object(_))) => {
                    invalid_field.get_or_insert(if key == "key" {
                        JfError::Validation(&["$.Key", "userDataDto"])
                    } else {
                        JfError::Validation(&["$.ItemId", "userDataDto"])
                    });
                }
                _ => {}
            }
        }
        patch.rating = patch.rating.or_else(|| likes.map(Some));
        Ok(ItemData(invalid_field.map_or(Ok(patch), Err)))
    }
}

async fn set_data(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
    body: Result<Json<ItemData>, JsonRejection>,
) -> JfResult<Response> {
    let patch = match body {
        Ok(Json(ItemData(patch))) => patch?,
        Err(e) if matches!(e.status(), StatusCode::PAYLOAD_TOO_LARGE | StatusCode::UNSUPPORTED_MEDIA_TYPE) => {
            return Ok(e.status().into_response());
        }
        Err(_) => return Err(JfError::Validation(&["$", "userDataDto"])),
    };
    let caller = path.target(&jellyfin, caller, &q).await?;
    if patch.rating.flatten().is_some_and(|v| !(0.0..=10.0).contains(&v)) {
        return Err(JfError::BadRequest("jellyfin.invalidRating"));
    }
    Ok(change(&jellyfin, &caller, &path.id, patch).await?.into_response())
}

async fn get_data(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
) -> JfResult<Json<UserData>> {
    let caller = path.target(&jellyfin, caller, &q).await?;
    change(&jellyfin, &caller, &path.id, Change::default()).await
}

/// Makes `change` to the work the caller sees, and answers its user data
/// as an item of it carries.
async fn change(jellyfin: &Jellyfin, caller: &Caller, id: &str, change: Change) -> JfResult<Json<UserData>> {
    crate::watched::update(jellyfin, caller, id, ItemUpdate::Patch(change)).await
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_body_changes_what_it_names() {
        let read = |text: &str| serde_json::from_str::<ItemData>(text).map(|body| body.0.unwrap());
        assert_eq!(
            read(r#"{"isFavorite":true,"PLAYED":false,"Likes":true}"#).unwrap(),
            Change { favorite: Some(true), played: Some(false), rating: Some(Some(LIKE)), ..Change::default() }
        );
        assert_eq!(read(r#"{"Rating":"7.4","Likes":false}"#).unwrap().rating, Some(Some(7.4)));
        assert_eq!(read(r#"{"Rating":0,"Likes":true}"#).unwrap().rating, Some(Some(0.0)));
        assert_eq!(read("{}").unwrap(), Change::default());
        assert_eq!(read(r#"{"Played":true,"Played":null}"#).unwrap(), Change::default());
        assert!(read(r#"{"Played":"true","Played":true}"#).is_err());
        assert!(read(r#"{"Played":true,"played":"false"}"#).is_err());
    }
}
