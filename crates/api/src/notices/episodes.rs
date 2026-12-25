//! The inbox groups arrivals by show. Only count episodes the profile
//! can play, both when making the story and when reading or sending it.
use catalog::{Access, CatalogError, EpisodePlace, WorkSummary};
use notifications::inbox::{Incoming, Story};
use std::collections::HashMap;
use uuid::Uuid;

use crate::AppState;

/// Each once: two episodes told of can be one by now.
pub fn ids(kind: &str, detail: &str) -> Vec<Uuid> {
    if kind != "new_episodes" {
        return Vec::new();
    }
    let mut ids: Vec<Uuid> = serde_json::from_str(detail).unwrap_or_default();
    ids.sort_unstable();
    ids.dedup();
    ids
}

pub(super) fn playable(works: &HashMap<Uuid, WorkSummary>, id: &Uuid) -> bool {
    works.get(id).is_some_and(|work| work.reachable > 0)
}

/// Where the episodes are, in the shows the profile may see.
pub(super) async fn places(
    state: &AppState,
    access: &Access,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, EpisodePlace>, CatalogError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    state.catalog.episode_places(access, ids).await
}

/// Leaves only `show`'s episodes that the profile can play now: one can have
/// moved to another show since, and the story names only its own.
fn keep(
    episodes: &mut Vec<Uuid>,
    show: Uuid,
    works: &HashMap<Uuid, WorkSummary>,
    places: &HashMap<Uuid, EpisodePlace>,
) {
    episodes.retain(|id| playable(works, id) && places.get(id).is_some_and(|place| place.show == show));
}

pub(super) fn recount(
    story: &mut Story,
    ids: &mut Vec<Uuid>,
    works: &HashMap<Uuid, WorkSummary>,
    places: &HashMap<Uuid, EpisodePlace>,
) -> bool {
    if story.kind != "new_episodes" {
        return true;
    }
    let Some(show) = story.work() else { return false };
    keep(ids, show, works, places);
    story.amount = ids.len() as i64;
    story.amount > 0
}

pub(super) async fn prepare(
    state: &AppState,
    access: &Access,
    show: Uuid,
    event: &mut Incoming,
) -> Result<bool, super::worker::Error> {
    if !state.catalog.follows_show(event.profile, show).await? {
        return Ok(false);
    }
    // Each arrival names the episode, its new library and the libraries
    // that already had a copy, even if temporarily offline.
    let arrivals: Vec<(Uuid, Uuid, Vec<Uuid>)> = serde_json::from_str(&event.detail)?;
    let mut episodes: Vec<_> = arrivals
        .into_iter()
        .filter(|(_, library, previous)| {
            access.sees_library(*library) && !previous.iter().any(|&id| access.sees_library(id))
        })
        .map(|(episode, _, _)| episode)
        .collect();
    if episodes.is_empty() {
        return Ok(false);
    }
    episodes.sort_unstable();
    episodes.dedup();
    let works = state.catalog.work_summaries(access, &episodes).await?;
    let places = places(state, access, &episodes).await?;
    keep(&mut episodes, show, &works, &places);
    event.amount = episodes.len() as i64;
    event.detail = serde_json::to_string(&episodes)?;
    Ok(!episodes.is_empty())
}

/// Say which only where they're one episode or a continuous run in one
/// season. Gaps can be episodes the profile can't see, so never imply that
/// the whole season is available.
pub fn run(language: &str, episodes: &[Uuid], places: &HashMap<Uuid, EpisodePlace>) -> Option<String> {
    let mut numbers = episodes
        .iter()
        .map(|id| {
            let place = places.get(id)?;
            Some((place.season?, place.number?))
        })
        .collect::<Option<Vec<_>>>()?;
    numbers.sort_unstable();
    let &(season, first) = numbers.first()?;
    let &(last_season, last) = numbers.last()?;
    if season != last_season || !numbers.windows(2).all(|pair| pair[0].1.checked_add(1) == Some(pair[1].1)) {
        return None;
    }
    let special = season == 0;
    let [season, first, last] = [season, first, last].map(|n| n.to_string());
    Some(match (special, first == last) {
        (true, true) => i18n::t_with(language, "notifications.special", &[("number", &first)]),
        (true, false) => i18n::t_with(language, "notifications.specialRun", &[("first", &first), ("last", &last)]),
        (false, true) => i18n::t_with(language, "notifications.episode", &[("season", &season), ("number", &first)]),
        (false, false) => i18n::t_with(
            language,
            "notifications.episodeRun",
            &[("season", &season), ("first", &first), ("last", &last)],
        ),
    })
}
