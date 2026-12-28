//! Favorites, likes and an item's user data (jellyfin.md#watch-state), by
//! the catalog's paths for My List and ratings, so a favorite here is in
//! My List in the web client and the other way round:
//!
//! - `/UserFavoriteItems/{id}` (and `/Users/{user}/FavoriteItems/{id}`):
//!   `POST` puts the work in My List, `DELETE` takes it out.
//! - `/UserItems/{id}/Rating` (and `/Users/{user}/Items/{id}/Rating`):
//!   `POST ?likes=true` rates it 10, `?likes=false` 2; `DELETE` clears it.
//! - `/UserItems/{id}/UserData` (and `/Users/{user}/Items/{id}/UserData`):
//!   `GET` reads it, `POST` sets `IsFavorite`, `Played`, `Likes` and
//!   `Rating`, and syncs the last played date and playback position.
//!
//! My List holds works at the top of their tree. A season or an episode
//! favorited here is left as it is, not a favorite, and answered so, so
//! the app shows what's kept; a like or a rating is kept on any kind.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use catalog::{CatalogError, Mark, RATING_LEAST, RATING_MOST};

use crate::client::{Body, Q};
use crate::erased::{erased, post};
use crate::items::{DISLIKE, LIKE, TICKS_PER_MS, UserData, asked_user, check_user, item_user_data};
use crate::{Caller, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userfavoriteitems/{id}", post(favorite).delete(erased(unfavorite)))
        .route("/users/{user}/favoriteitems/{id}", post(user_favorite).delete(erased(user_unfavorite)))
        .route("/useritems/{id}/rating", post(rate).delete(erased(unrate)))
        .route("/users/{user}/items/{id}/rating", post(user_rate).delete(erased(user_unrate)))
        .route("/useritems/{id}/userdata", post(set_data).get(erased(get_data)))
        .route("/users/{user}/items/{id}/userdata", post(user_set_data).get(erased(user_get_data)))
}

/// What a request changes.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Change {
    favorite: Option<bool>,
    played: Option<bool>,
    at: Option<i64>,
    position: Option<i64>,
    /// A rating to keep, 1 to 10, or `Some(None)` to clear it.
    rating: Option<Option<i64>>,
}

async fn favorite(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    asked_user(&caller, &q)?;
    change(&jellyfin, &caller, &id, Change { favorite: Some(true), ..Change::default() }).await
}

async fn unfavorite(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    asked_user(&caller, &q)?;
    change(&jellyfin, &caller, &id, Change { favorite: Some(false), ..Change::default() }).await
}

async fn user_favorite(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    change(&jellyfin, &caller, &id, Change { favorite: Some(true), ..Change::default() }).await
}

async fn user_unfavorite(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    change(&jellyfin, &caller, &id, Change { favorite: Some(false), ..Change::default() }).await
}

/// A like as a rating: 10 for a like, 2 for a dislike (jellyfin.md, Rating).
fn liked(q: &Q) -> JfResult<Change> {
    let likes = q.flag("likes").ok_or(JfError::BadRequest("jellyfin.notALike"))?;
    Ok(Change { rating: Some(Some(if likes { LIKE } else { DISLIKE })), ..Change::default() })
}

async fn rate(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    asked_user(&caller, &q)?;
    change(&jellyfin, &caller, &id, liked(&q)?).await
}

async fn unrate(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    asked_user(&caller, &q)?;
    change(&jellyfin, &caller, &id, Change { rating: Some(None), ..Change::default() }).await
}

async fn user_rate(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
    q: Q,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    change(&jellyfin, &caller, &id, liked(&q)?).await
}

async fn user_unrate(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    change(&jellyfin, &caller, &id, Change { rating: Some(None), ..Change::default() }).await
}

/// What a `UserData` body changes: `IsFavorite`, `Played`, and the rating
/// by `Rating` (1 to 10, rounded; below a half star, none) or else
/// `Likes`. Read the date and position before changing anything.
fn body_change(body: &Body) -> JfResult<Change> {
    let at = match body.get("LastPlayedDate") {
        None => None,
        Some(value) => {
            crate::watched::played_date(value.as_str().ok_or(JfError::BadRequest("jellyfin.invalidPlayedDate"))?)?
        }
    };
    let position = match body.number("PlaybackPositionTicks") {
        Some(ticks) if ticks >= 0 => Some(ticks / TICKS_PER_MS),
        None if body.get("PlaybackPositionTicks").is_none() => None,
        _ => return Err(JfError::BadRequest("jellyfin.invalidPlaybackPosition")),
    };
    let rating = match body.number_f64("Rating") {
        Some(r) if r.is_finite() && r < 0.5 => Some(None),
        Some(r) if r.is_finite() => {
            let r = r.round().clamp(RATING_LEAST as f64, RATING_MOST as f64) as i64;
            Some(Some(r))
        }
        _ => body.flag("Likes").map(|likes| Some(if likes { LIKE } else { DISLIKE })),
    };
    Ok(Change { favorite: body.flag("IsFavorite"), played: body.flag("Played"), rating, at, position })
}

async fn set_data(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
    body: Body,
) -> JfResult<Json<UserData>> {
    asked_user(&caller, &q)?;
    change(&jellyfin, &caller, &id, body_change(&body)?).await
}

async fn user_set_data(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
    body: Body,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    change(&jellyfin, &caller, &id, body_change(&body)?).await
}

async fn get_data(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    asked_user(&caller, &q)?;
    change(&jellyfin, &caller, &id, Change::default()).await
}

async fn user_get_data(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    change(&jellyfin, &caller, &id, Change::default()).await
}

/// Makes `change` to the work the caller sees, and answers its user data
/// as an item of it carries.
async fn change(jellyfin: &Jellyfin, caller: &Caller, id: &str, change: Change) -> JfResult<Json<UserData>> {
    let named = jellyfin.item_named(caller.token.id, id).ok_or(JfError::NotFound)?;
    let work = named.id;
    let catalog = &jellyfin.inner.catalog;
    let profile = caller.token.profile;
    if !catalog.sees(&caller.limits.access, work).await? {
        return Err(JfError::NotFound);
    }
    // Apps also post a whole item back to change one field. Its
    // unchanged Played flag mustn't clear a rewatch or mark every
    // episode of a partly watched show unwatched.
    let mut played = change.played;
    let mut position = change.position;
    if change.at.is_some()
        || (played.is_some() && (position.is_some() || change.favorite.is_some() || change.rating.is_some()))
    {
        let current = item_user_data(jellyfin, caller, work).await?;
        let correcting = change.at.is_some_and(|at| !current.played_at(at));
        // A date with a position belongs to that position unless
        // the app explicitly marks the title watched.
        let date_only = played.is_none() && position.is_none() && current.position() == 0;
        if correcting && current.played() && (played == Some(true) || date_only) {
            played = Some(true);
        } else if played == Some(current.played()) {
            played = None;
        }
        if !correcting && named.copy.is_none() && position == Some(current.position()) && played.is_none() {
            position = None;
        }
        if played.is_none() && position.is_none() && change.favorite.is_none() && change.rating.is_none() {
            return Ok(Json(current));
        }
    }
    let mut progress = None;
    if let Some(ms) = position
        && change.played != Some(true)
        && let Some(place) = crate::sessionless::position_in(jellyfin, caller, work, named.copy, ms).await?
    {
        // A sync past the end is a mark, not another viewing on each retry.
        if catalog::past_watched(ms, place.duration, place.credits) {
            played = Some(true);
        } else {
            progress = Some(place);
        }
    }
    if let Some(favorite) = change.favorite {
        match catalog.set_listed(profile, work, favorite).await {
            Ok(Some(_)) => {}
            Ok(None) => return Err(JfError::NotFound),
            // A season or an episode isn't in My List: answered as it is.
            Err(CatalogError::Invalid { .. }) => {}
            Err(err) => return Err(err.into()),
        }
    }
    if let Some(rating) = change.rating {
        catalog.set_rating(profile, work, rating).await?.ok_or(JfError::NotFound)?;
    }
    if let Some(played) = played {
        // As `/UserPlayedItems` marks it: a show's or a season's episodes,
        // a double episode's halves together.
        let mark = if played { change.at.map_or(Mark::Watched, Mark::WatchedAt) } else { Mark::Unwatched };
        let _marked = crate::watched::mark(jellyfin, caller, id, mark).await?;
    }
    if let Some(place) = progress {
        catalog.sync_position(&place, change.at).await?;
    }
    item_user_data(jellyfin, caller, work).await.map(Json)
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
        assert_eq!(body_change(&rated).unwrap().rating, Some(Some(7)), "a rating over a like");
        let high = Body(serde_json::json!({ "Rating": 40 }));
        assert_eq!(body_change(&high).unwrap().rating, Some(Some(RATING_MOST)));
        let none = Body(serde_json::json!({ "Rating": 0, "Likes": true }));
        assert_eq!(body_change(&none).unwrap().rating, Some(None), "0 is no rating");
        assert_eq!(body_change(&Body(serde_json::json!({}))).unwrap(), Change::default());
    }
}
