//! The inbox groups arrivals by show. Only count episodes the profile
//! can play, both when making the story and when reading or sending it.
use catalog::{Access, WorkSummary};
use notifications::inbox::{Incoming, Story};
use std::collections::HashMap;
use uuid::Uuid;

use crate::AppState;

pub(super) fn ids(kind: &str, detail: &str) -> Vec<Uuid> {
    if kind == "new_episodes" { serde_json::from_str(detail).unwrap_or_default() } else { Vec::new() }
}

pub(super) fn playable(works: &HashMap<Uuid, WorkSummary>, id: &Uuid) -> bool {
    works.get(id).is_some_and(|work| work.reachable > 0)
}

pub(super) fn recount(story: &mut Story, ids: &[Uuid], works: &HashMap<Uuid, WorkSummary>) -> bool {
    if story.kind != "new_episodes" {
        return true;
    }
    story.amount = ids.iter().filter(|id| playable(works, id)).count() as i64;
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
    let places = state.catalog.episode_places(access, &episodes).await?;
    episodes.retain(|id| playable(&works, id) && places.get(id).is_some_and(|p| p.show == show));
    event.amount = episodes.len() as i64;
    event.detail = serde_json::to_string(&episodes)?;
    Ok(!episodes.is_empty())
}
