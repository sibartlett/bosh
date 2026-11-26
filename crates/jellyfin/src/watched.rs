//! Marking played and unplayed (jellyfin.md#watch-state):
//! `/UserPlayedItems/{id}` and `/Users/{user}/PlayedItems/{id}`, by the
//! catalog's one path for marks, so a mark here shows in the web client
//! and the other way round. A work already so is left as it is, as the
//! web client's marks are; `datePlayed` isn't taken.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::routing::post;
use catalog::{Mark, PeopleData};

use crate::client::Q;
use crate::ids::{hex, parse};
use crate::items::{UserData, check_user, user_data};
use crate::{Caller, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userplayeditems/{id}", post(played).delete(unplayed))
        .route("/users/{user}/playeditems/{id}", post(user_played).delete(user_unplayed))
}

async fn played(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
    mark(&jellyfin, &caller, &id, Mark::Watched).await
}

async fn unplayed(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    if let Some(user) = q.get("userId") {
        check_user(&caller, user)?;
    }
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

/// Marks the work and answers its watch state as apps read it. Once the
/// mark is kept it's answered, even if its place can't be read back.
async fn mark(jellyfin: &Jellyfin, caller: &Caller, id: &str, mark: Mark) -> JfResult<Json<UserData>> {
    let work = parse(id).ok_or(JfError::NotFound)?;
    let catalog = &jellyfin.inner.catalog;
    let profile = caller.token.profile;
    if !catalog.sees(&caller.limits.access, work).await? {
        return Err(JfError::NotFound);
    }
    let marked = catalog.mark_watched(profile, work, mark).await?.ok_or(JfError::NotFound)?;
    let data = match catalog.people_data(profile, &[work]).await {
        Ok(mut data) => data.remove(&work),
        Err(err) => {
            tracing::warn!("a mark's place can't be read back: {err}");
            None
        }
    }
    .unwrap_or(PeopleData {
        watched: marked.now.watched,
        times_watched: marked.now.times_watched,
        last_watched: marked.now.last_watched,
        ..PeopleData::default()
    });
    let duration = catalog.durations(&[work]).await.ok().and_then(|d| d.get(&work).copied());
    Ok(Json(user_data(&hex(work), Some(&data), duration)))
}
