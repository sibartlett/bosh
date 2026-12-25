//! The inbox groups arrivals by show. Only count episodes the profile
//! can play, both when making the story and when reading or sending it.
use catalog::{Access, CatalogError, EpisodePlace, WorkSummary};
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
pub(super) fn run(language: &str, episodes: &[Uuid], places: &HashMap<Uuid, EpisodePlace>) -> Option<String> {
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

#[test]
fn only_one_run_of_episodes_is_spelled_out() {
    let words = |at: &[(Option<i64>, Option<i64>)]| {
        let ids: Vec<_> = (1..=at.len() as u128).map(Uuid::from_u128).collect();
        let place = |&(season, number): &(_, _)| EpisodePlace {
            show: Uuid::nil(),
            show_title: String::new(),
            season,
            number,
            last_number: None,
        };
        run("en", &ids, &ids.iter().copied().zip(at.iter().map(place)).collect())
    };
    let at = |season, number| (Some(season), Some(number));
    assert_eq!(words(&[at(2, 1)]).as_deref(), Some("Season 2, episode 1"));
    assert_eq!(words(&[at(3, 4), at(3, 2), at(3, 3)]).as_deref(), Some("Season 3, episodes 2 to 4"));
    assert_eq!(words(&[at(0, 3)]).as_deref(), Some("Special 3"));
    assert_eq!(words(&[at(0, 3), at(0, 4)]).as_deref(), Some("Specials 3 to 4"));
    for scattered in
        [vec![at(1, 1), at(1, 3)], vec![at(1, 9), at(2, 10)], vec![(Some(1), None)], vec![(None, Some(1))], vec![]]
    {
        assert_eq!(words(&scattered), None, "{scattered:?}");
    }
}
