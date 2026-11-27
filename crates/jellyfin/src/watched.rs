//! Marking played and unplayed (jellyfin.md#watch-state):
//! `/UserPlayedItems/{id}` and `/Users/{user}/PlayedItems/{id}`, by the
//! catalog's one path for marks, so a mark here shows in the web client
//! and the other way round. A work already so is left as it is, as the
//! web client's marks are; `datePlayed` isn't taken. A show or a season
//! is marked by marking each of its episodes here.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::routing::post;
use catalog::{Mark, PeopleData};

use crate::client::Q;
use crate::ids::{hex, parse};
use crate::items::{UserData, check_user, folder_data, user_data};
use crate::shows;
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
    let kind = catalog.work_summaries(&caller.limits.access, &[work]).await?.remove(&work).map(|w| w.kind);
    if let Some(kind @ ("show" | "season")) = kind.as_deref() {
        return mark_episodes(jellyfin, caller, work, kind == "show", mark).await;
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

/// Marks each episode here of a show (or of a season), and answers its
/// watch state as apps read a show's or season's.
///
/// Worked out here, episode by episode, until the catalog marks a show or
/// a season itself (with shows' playback): then this asks it.
async fn mark_episodes(
    jellyfin: &Jellyfin,
    caller: &Caller,
    work: uuid::Uuid,
    is_show: bool,
    mark: Mark,
) -> JfResult<Json<UserData>> {
    let catalog = &jellyfin.inner.catalog;
    let show = if is_show {
        work
    } else {
        catalog.parents(&[work]).await?.get(&work).map(|(_, show)| *show).ok_or(JfError::NotFound)?
    };
    let tree = shows::tree(jellyfin, caller, show).await?.ok_or(JfError::NotFound)?;
    let episodes: Vec<uuid::Uuid> =
        tree.episodes.iter().filter(|e| e.here() && (is_show || e.row.season == work)).map(|e| e.row.id).collect();
    for episode in &episodes {
        catalog.mark_watched(caller.token.profile, *episode, mark).await?;
    }
    let here = i64::try_from(episodes.len()).unwrap_or(i64::MAX);
    let watched = if mark == Mark::Watched { here } else { 0 };
    Ok(Json(folder_data(&hex(work), here, watched)))
}
