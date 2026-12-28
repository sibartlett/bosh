//! Played-item routes reset progress. A dated mark counts another play,
//! even if its date is the same (jellyfin.md#watch-state).

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use catalog::ItemUpdate;

use crate::client::Q;
use crate::erased::{erased, post};
use crate::ids::{hex, parse};
use crate::items::{TICKS_PER_MS, UserData, item_user_data, user_data};
use crate::{Caller, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/userplayeditems/{id}", post(played).delete(erased(unplayed)))
        .route("/users/{user}/playeditems/{id}", post(played).delete(erased(unplayed)))
}

/// Both item URL forms. A user in the path takes precedence.
#[derive(serde::Deserialize)]
pub(crate) struct ItemPath {
    pub(crate) id: String,
    user: Option<String>,
}

impl ItemPath {
    /// Item data alone may address another profile. Keep the token itself
    /// unchanged outside this request and apply the target's library limits.
    pub(crate) async fn target(&self, jellyfin: &Jellyfin, mut caller: Caller, q: &Q) -> JfResult<Caller> {
        let user = self.user.as_deref().or_else(|| q.get("userId"));
        let Some(user) = user else { return Ok(caller) };
        let id = parse(user).ok_or(JfError::BadRequest("jellyfin.invalidUserId"))?;
        if id.is_nil() || id == caller.token.profile {
            return Ok(caller);
        }
        if !caller.token.role.is_admin() {
            return Err(JfError::Forbidden);
        }
        let profile = jellyfin.inner.accounts.profile_by_id(id).await?.ok_or(JfError::NotFound)?;
        caller.token.profile = id;
        caller.token.role = profile.role;
        caller.token.account = profile.account;
        caller.limits = jellyfin.limits_of(&caller.token).await?;
        Ok(caller)
    }
}

/// UTC ticks since 1970. The query also accepts a compact UTC timestamp.
pub(crate) fn played_date(text: &str) -> JfResult<i64> {
    let text = text.trim();
    let utc = jiff::tz::TimeZone::UTC;
    let at = if text.len() == 14 && text.bytes().all(|b| b.is_ascii_digit()) {
        jiff::civil::DateTime::strptime("%Y%m%d%H%M%S", text).and_then(|date| utc.to_timestamp(date))
    } else if text.len() == 10 {
        text.parse::<jiff::civil::Date>().and_then(|date| utc.to_timestamp(date.at(0, 0, 0, 0)))
    } else {
        text.parse::<jiff::Timestamp>()
            .or_else(|_| text.parse::<jiff::civil::DateTime>().and_then(|date| utc.to_timestamp(date)))
    }
    .map_err(|_| JfError::BadRequest("jellyfin.invalidPlayedDate"))?;
    if utc.to_datetime(at).year() < 1 {
        return Err(JfError::BadRequest("jellyfin.invalidPlayedDate"));
    }
    Ok(at.as_nanosecond().div_euclid(100) as i64)
}

fn played_mark(q: &Q) -> JfResult<ItemUpdate> {
    Ok(ItemUpdate::Played(q.get("datePlayed").map(played_date).transpose()?))
}

async fn played(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
) -> JfResult<Json<UserData>> {
    let caller = path.target(&jellyfin, caller, &q).await?;
    update(&jellyfin, &caller, &path.id, played_mark(&q)?).await
}

async fn unplayed(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(path): Path<ItemPath>,
    q: Q,
) -> JfResult<Json<UserData>> {
    let caller = path.target(&jellyfin, caller, &q).await?;
    update(&jellyfin, &caller, &path.id, ItemUpdate::Unplayed).await
}

/// Resolve the named item under the target profile's limits. Played-item
/// requests cover a folder's children. A direct write is for that item alone.
pub(crate) async fn update(
    jellyfin: &Jellyfin,
    caller: &Caller,
    id: &str,
    update: ItemUpdate,
) -> JfResult<Json<UserData>> {
    let named = jellyfin.item_named(caller.token.id, id).ok_or(JfError::NotFound)?;
    let work = named.id;
    let catalog = &jellyfin.inner.catalog;
    let (access, profile) = (&caller.limits.access, caller.token.profile);
    let kind = catalog.work_summaries(access, &[work]).await?.remove(&work).ok_or(JfError::NotFound)?.kind;
    let folder = matches!(kind.as_str(), "show" | "season");
    if let ItemUpdate::Patch(patch) = update {
        let copy = if !folder && patch.position_ticks.is_some_and(|ticks| ticks >= TICKS_PER_MS) {
            catalog
                .work_to_play(access, work)
                .await?
                .and_then(|found| found.copies.into_iter().find(|c| named.copy.is_none_or(|id| id == c.id)))
        } else {
            None
        };
        catalog.update_item_data(profile, &[work], update, copy.as_ref()).await?;
    } else {
        let works = if folder {
            let (show, season) = if kind == "show" {
                (work, None)
            } else {
                let (show, number) = catalog.show_of_season(work).await?.ok_or(JfError::NotFound)?;
                (show, Some(number))
            };
            let episodes = catalog.show_episodes(access, profile, show).await?;
            let mut works = Vec::new();
            let mut missing = Vec::new();
            for episode in episodes.into_iter().filter(|e| season.is_none_or(|n| e.season == n)) {
                if episode.here {
                    works.push(episode.id);
                } else if matches!(update, ItemUpdate::Unplayed) {
                    missing.push(episode.id);
                }
            }
            // Jellyfin also resets missing episodes. A copy outside the
            // profile's libraries can look missing, so check access again.
            if !missing.is_empty() {
                works.extend(catalog.work_summaries(access, &missing).await?.into_keys());
            }
            works
        } else {
            let mut works = catalog.played_with_seen(access, work).await?;
            works.push(work);
            works
        };
        catalog.update_item_data(profile, &works, update, None).await?;
    }
    if folder {
        return item_user_data(jellyfin, caller, work).await.map(Json);
    }
    // A double episode's second half and extras aren't listed separately.
    // A successful write to either must still return its data.
    let data = catalog.people_data(profile, &[work]).await?;
    let duration = catalog.durations(access, &[work]).await?.remove(&work);
    Ok(Json(user_data(&hex(work), data.get(&work), duration)))
}
