//! Marking played and unplayed (jellyfin.md#watch-state):
//! `/UserPlayedItems/{id}` and `/Users/{user}/PlayedItems/{id}`, by the
//! catalog's one path for marks, so a mark here shows in the web client
//! and the other way round. A work already so is left as it is, as the
//! web client's marks are; `datePlayed` isn't taken.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::routing::post;
use catalog::Mark;

use crate::ids::{hex, parse};
use crate::items::{UserData, check_user, user_data};
use crate::{Caller, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userplayeditems/{id}", post(played).delete(unplayed))
        .route("/users/{user}/playeditems/{id}", post(user_played).delete(user_unplayed))
}

async fn played(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>) -> JfResult<Json<UserData>> {
    mark(&jellyfin, &caller, &id, Mark::Watched).await
}

async fn unplayed(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
) -> JfResult<Json<UserData>> {
    mark(&jellyfin, &caller, &id, Mark::Unwatched).await
}

async fn user_played(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    mark(&jellyfin, &caller, &id, Mark::Watched).await
}

async fn user_unplayed(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    mark(&jellyfin, &caller, &id, Mark::Unwatched).await
}

/// Marks the work and answers its watch state as apps read it.
async fn mark(jellyfin: &Jellyfin, caller: &Caller, id: &str, mark: Mark) -> JfResult<Json<UserData>> {
    let work = parse(id).ok_or(JfError::NotFound)?;
    let catalog = &jellyfin.inner.catalog;
    let profile = caller.token.profile;
    catalog.mark_watched(profile, work, mark).await?.ok_or(JfError::NotFound)?;
    let data = catalog.people_data(profile, &[work]).await?;
    let duration = catalog.durations(&[work]).await?.get(&work).copied();
    Ok(Json(user_data(&hex(work), data.get(&work), duration)))
}
