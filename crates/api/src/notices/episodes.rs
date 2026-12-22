//! The inbox groups arrivals by show. Only count episodes the profile
//! can play, both when making the story and when reading or sending it.
use catalog::{Access, WorkSummary};
use notifications::inbox::{Incoming, Story};
use std::collections::HashMap;
use uuid::Uuid;

use crate::AppState;

/// Each once: two episodes told of can be one by now.
pub(super) fn ids(kind: &str, detail: &str) -> Vec<Uuid> {
    if kind != "new_episodes" {
        return Vec::new();
    }
    let mut ids: Vec<Uuid> = serde_json::from_str(detail).unwrap_or_default();
    ids.sort_unstable();
    ids.dedup();
    ids
}

#[test]
fn episodes_merged_since_count_once() {
    let [a, b] = [1, 2].map(Uuid::from_u128);
    assert_eq!(ids("new_episodes", &serde_json::to_string(&[b, a, b]).unwrap_or_default()), [a, b]);
}

pub(super) fn playable(works: &HashMap<Uuid, WorkSummary>, id: &Uuid) -> bool {
    works.get(id).is_some_and(|work| work.reachable > 0)
}

pub(super) fn recount(story: &mut Story, ids: &mut Vec<Uuid>, works: &HashMap<Uuid, WorkSummary>) -> bool {
    if story.kind != "new_episodes" {
        return true;
    }
    ids.retain(|id| playable(works, id));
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
    let places = state.catalog.episode_places(access, &episodes).await?;
    episodes.retain(|id| playable(&works, id) && places.get(id).is_some_and(|p| p.show == show));
    event.amount = episodes.len() as i64;
    event.detail = serde_json::to_string(&episodes)?;
    Ok(!episodes.is_empty())
}

/// Only span a continuous run in one season. Gaps can be episodes the
/// profile can't see, so never imply that the whole season is available.
pub(super) fn range(story: &Story, episodes: &[Uuid], places: &HashMap<Uuid, catalog::EpisodePlace>) -> Option<String> {
    let show = story.work()?;
    let mut numbers = episodes
        .iter()
        .map(|id| {
            let place = places.get(id)?;
            if place.show != show {
                return None;
            }
            Some((place.season?, place.number?))
        })
        .collect::<Option<Vec<_>>>()?;
    numbers.sort_unstable();
    let &(season, first) = numbers.first()?;
    let &(last_season, last) = numbers.last()?;
    if numbers.len() == 1 {
        return Some(format!("S{season} E{first}"));
    }
    if season != last_season || !numbers.windows(2).all(|pair| pair[0].1.checked_add(1) == Some(pair[1].1)) {
        return None;
    }
    Some(format!("S{season} E{first}–{last}"))
}
