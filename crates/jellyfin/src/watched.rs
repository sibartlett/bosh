//! Marking played and unplayed (jellyfin.md#watch-state):
//! `/UserPlayedItems/{id}` and `/Users/{user}/PlayedItems/{id}`, by the
//! catalog's one path for marks, so a mark here shows in the web client
//! and the other way round. A work already so is left as it is, as the
//! web client's marks are, unless `datePlayed` corrects its date. A show or a season
//! is marked as the web marks it, by the catalog's show and season marks,
//! and a file of two episodes by marking both.

use std::collections::HashMap;

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use catalog::{Mark, PeopleData};

use crate::client::Q;
use crate::erased::{erased, post};
use crate::ids::hex;
use crate::items::{UserData, asked_user, check_user, folder_data, user_data};
use crate::shows;
use crate::{Caller, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userplayeditems/{id}", post(played).delete(erased(unplayed)))
        .route("/users/{user}/playeditems/{id}", post(user_played).delete(erased(user_unplayed)))
}

/// Jellyfin also accepts a compact UTC timestamp. Some clients send
/// the start of the calendar for an unknown date.
pub(crate) fn played_date(text: &str) -> JfResult<Option<i64>> {
    let text = text.trim();
    let at = if text.len() == 14 && text.bytes().all(|b| b.is_ascii_digit()) {
        jiff::civil::DateTime::strptime("%Y%m%d%H%M%S", text)
            .ok()
            .and_then(|date| jiff::tz::TimeZone::UTC.to_timestamp(date).ok())
            .map(|at| at.as_millisecond())
    } else if text.len() == 10 {
        context::time::day_number(text).map(|days| days * 86_400_000)
    } else {
        crate::live_tv::moment(text)
    }
    .ok_or(JfError::BadRequest("jellyfin.invalidPlayedDate"))?;
    Ok((at > 0).then_some(at))
}

fn played_mark(q: &Q) -> JfResult<Mark> {
    let at = q.get("datePlayed").map(played_date).transpose()?.flatten();
    Ok(at.map_or(Mark::Watched, Mark::WatchedAt))
}

async fn played(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    asked_user(&caller, &q)?;
    mark(&jellyfin, &caller, &id, played_mark(&q)?).await
}

async fn unplayed(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<UserData>> {
    asked_user(&caller, &q)?;
    mark(&jellyfin, &caller, &id, Mark::Unwatched).await
}

async fn user_played(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((user, id)): Path<(String, String)>,
    q: Q,
) -> JfResult<Json<UserData>> {
    check_user(&caller, &user)?;
    mark(&jellyfin, &caller, &id, played_mark(&q)?).await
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
pub(crate) async fn mark(jellyfin: &Jellyfin, caller: &Caller, id: &str, mark: Mark) -> JfResult<Json<UserData>> {
    let work = jellyfin.item_named(caller.token.id, id).ok_or(JfError::NotFound)?.id;
    let catalog = &jellyfin.inner.catalog;
    let profile = caller.token.profile;
    if !catalog.sees(&caller.limits.access, work).await? {
        return Err(JfError::NotFound);
    }
    let kind = catalog.work_summaries(&caller.limits.access, &[work]).await?.remove(&work).map(|w| w.kind);
    if let Some(kind @ ("show" | "season")) = kind.as_deref() {
        return mark_episodes(jellyfin, caller, work, kind == "show", mark).await;
    }
    // A double episode's two halves play as one, so they're marked as one
    // (catalog.md#next-up), as the web marks them.
    let with = catalog.played_with_seen(&caller.limits.access, work).await?;
    let marked = if with.is_empty() {
        catalog.mark_watched(profile, work, mark).await?.ok_or(JfError::NotFound)?
    } else {
        let marks: Vec<_> = std::iter::once(work).chain(with).map(|w| (w, mark)).collect();
        let marked = catalog.mark_together(profile, &marks).await?;
        marked.into_iter().find(|(w, _)| *w == work).map(|(_, m)| m).ok_or(JfError::NotFound)?
    };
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
    let durations = catalog.durations(&caller.limits.access, &[work]).await;
    let duration = durations.ok().and_then(|d| d.get(&work).copied());
    Ok(Json(user_data(&hex(work), Some(&data), duration)))
}

/// Marks a show's or a season's episodes, as the web's show and season
/// marks do (catalog.md#next-up): those aired with a copy here that the
/// caller sees, a show's own (its specials when they're all it has),
/// a season's its own, at once. Answers its watch state as apps read a
/// show's or season's: a double episode's file counted once.
async fn mark_episodes(
    jellyfin: &Jellyfin,
    caller: &Caller,
    work: uuid::Uuid,
    is_show: bool,
    mark: Mark,
) -> JfResult<Json<UserData>> {
    let catalog = &jellyfin.inner.catalog;
    let (access, profile) = (&caller.limits.access, caller.token.profile);
    let (show, season) = if is_show {
        (work, None)
    } else {
        let (show, number) = catalog.show_of_season(work).await?.ok_or(JfError::NotFound)?;
        (show, Some(number))
    };
    let tree = shows::tree(jellyfin, caller, show).await?.ok_or(JfError::NotFound)?;
    let mut episodes = catalog.episodes_to_mark(access, profile, show, season).await?;
    if episodes.is_empty() && is_show {
        episodes = catalog.episodes_to_mark(access, profile, show, Some(0)).await?;
    }
    let marks: Vec<_> = episodes.iter().map(|e| (*e, mark)).collect();
    let marked: HashMap<uuid::Uuid, bool> =
        catalog.mark_many(profile, &marks).await?.into_iter().map(|(e, m)| (e, m.now.watched)).collect();
    let items: Vec<&shows::Episode> = tree.episodes.iter().filter(|e| marked.contains_key(&e.row.id)).collect();
    let here = i64::try_from(items.len()).unwrap_or(i64::MAX);
    let watched = i64::try_from(items.iter().filter(|e| marked[&e.row.id]).count()).unwrap_or(i64::MAX);
    // Kept already: answered even if its own marks can't be read back.
    let own = catalog.people_data(profile, &[work]).await.unwrap_or_else(|err| {
        tracing::warn!("a show's My List and rating can't be read back for a Jellyfin app: {err}");
        HashMap::new()
    });
    Ok(Json(folder_data(&hex(work), here, watched).with_own(own.get(&work))))
}
