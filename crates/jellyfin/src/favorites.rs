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
use axum::extract::{Path, State};
use catalog::{ItemPatch as Change, ItemUpdate};

use crate::client::{Body, Q};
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

/// Validate all fields before changing any of them. Null leaves a field
/// alone, and an explicit rating follows (and overrides) a like.
fn body_change(body: &Body) -> JfResult<Change> {
    let invalid = || JfError::BadRequest("jellyfin.invalidItemData");
    if !body.0.is_object() {
        return Err(invalid());
    }
    let flag = |key| {
        body.get(key)
            .map(|value| {
                value.as_bool().or_else(|| value.as_str()?.to_ascii_lowercase().parse().ok()).ok_or_else(invalid)
            })
            .transpose()
    };
    let number = |key| body.get(key).map(|_| body.number(key).ok_or_else(invalid)).transpose();
    let date_ticks =
        body.get("LastPlayedDate").map(|v| crate::watched::played_date(v.as_str().ok_or_else(invalid)?)).transpose()?;
    let count = number("PlayCount")?.map(i32::try_from).transpose().map_err(|_| invalid())?;
    let likes = flag("Likes")?.map(|likes| if likes { LIKE } else { DISLIKE });
    let rating = body
        .get("Rating")
        .map(|_| body.number_f64("Rating").filter(|v| (0.0..=10.0).contains(v)).ok_or_else(invalid))
        .transpose()?
        .or(likes);
    Ok(Change {
        favorite: flag("IsFavorite")?,
        played: flag("Played")?,
        count,
        date_ticks,
        position_ticks: number("PlaybackPositionTicks")?,
        rating: rating.map(Some),
    })
}

async fn set_data(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
    Json(value): Json<serde_json::Value>,
) -> JfResult<Json<UserData>> {
    let caller = path.target(&jellyfin, caller, &q).await?;
    change(&jellyfin, &caller, &path.id, body_change(&Body(value))?).await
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
        let body = Body(serde_json::json!({ "isFavorite": "true", "PLAYED": false, "Likes": true }));
        assert_eq!(
            body_change(&body).unwrap(),
            Change { favorite: Some(true), played: Some(false), rating: Some(Some(LIKE)), ..Change::default() }
        );
        let rated = Body(serde_json::json!({ "Rating": "7.4", "Likes": false }));
        assert_eq!(body_change(&rated).unwrap().rating, Some(Some(7.4)), "a rating over a like");
        let high = Body(serde_json::json!({ "Rating": 40 }));
        assert!(body_change(&high).is_err());
        let none = Body(serde_json::json!({ "Rating": 0, "Likes": true }));
        assert_eq!(body_change(&none).unwrap().rating, Some(Some(0.0)));
        assert_eq!(body_change(&Body(serde_json::json!({}))).unwrap(), Change::default());
    }
}
