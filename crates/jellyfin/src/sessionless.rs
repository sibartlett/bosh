//! A place an app reports with no session of playback's alive: its session
//! ended while it was paused, it never asked `PlaybackInfo`, or the server
//! has started again since (jellyfin.md#watch-state).

use std::collections::VecDeque;

use catalog::{PlayedTo, Viewing};
use uuid::Uuid;

use crate::play::PLAYS_AT_MOST;
use crate::{Caller, Jellyfin};

/// How long a work marked watched stays so for a report past 90 % with no
/// play to say otherwise: the same viewing, not another.
const WATCHED_AGAIN_AFTER_MS: i64 = 6 * 60 * 60 * 1000;

/// Where plays the server doesn't know were last written to be, having gone
/// back after they counted as watched: each with its token, the latest last.
#[derive(Default)]
pub(crate) struct WentBack(VecDeque<(Uuid, PlayedTo)>);

impl WentBack {
    fn of(&self, token: Uuid, work: Uuid) -> Option<PlayedTo> {
        self.0.iter().find(|(whose, to)| *whose == token && to.work == work).map(|(_, to)| to.clone())
    }

    /// Remembers the place, or that there's none now.
    fn set(&mut self, token: Uuid, work: Uuid, to: Option<PlayedTo>) {
        self.0.retain(|(whose, to)| *whose != token || to.work != work);
        self.0.extend(to.map(|to| (token, to)));
        if self.0.len() > PLAYS_AT_MOST {
            self.0.pop_front();
        }
    }
}

/// Writes where `caller` got to in `work`, by the catalog's rules, in its
/// play's `viewing`; with no play, in the one that marked it watched not long
/// ago. Whether it was written: the work may be gone.
pub(crate) async fn keep(
    jellyfin: &Jellyfin,
    caller: &Caller,
    work: Uuid,
    copy: Option<Uuid>,
    position: i64,
    viewing: Option<&Viewing>,
) -> Result<bool, catalog::CatalogError> {
    let catalog = &jellyfin.inner.catalog;
    let Some(found) = catalog.work_to_play(&caller.limits.access, work).await? else { return Ok(false) };
    let copy = match copy {
        Some(id) => found.copies.iter().find(|c| c.id == id),
        None => found.copies.first(),
    };
    let Some(copy) = copy else { return Ok(false) };
    let (token, profile) = (caller.token.id, caller.token.profile);
    let played = PlayedTo {
        profile,
        work,
        copy: copy.id,
        edition_key: copy.edition_key.clone(),
        position,
        duration: copy.duration,
        // Past the credits marker counts as past 90 % does
        // (playback.md#progress-and-markers).
        credits: catalog.timeline_of(copy.id, None).await?.credits_from(copy.duration),
    };
    if let Some(viewing) = viewing {
        catalog.played_in(viewing, &played).await?;
        return Ok(true);
    }
    let data = catalog.people_data(profile, &[work]).await?;
    let now = jellyfin.inner.context.now_ms();
    let counted = data
        .get(&work)
        .is_some_and(|d| d.watched && d.last_watched.is_some_and(|at| now - at < WATCHED_AGAIN_AFTER_MS));
    let viewing = match counted {
        true => Viewing::counted(jellyfin.plays().unknown.of(token, work)),
        false => Viewing::default(),
    };
    catalog.played_in(&viewing, &played).await?;
    let back = viewing.back().await;
    jellyfin.plays().unknown.set(token, work, back);
    Ok(true)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn at(work: usize, position: i64) -> PlayedTo {
        PlayedTo {
            profile: Uuid::from_u128(1),
            work: Uuid::from_u128(work as u128),
            copy: Uuid::from_u128(2),
            edition_key: String::new(),
            position,
            duration: None,
            credits: None,
        }
    }

    #[test]
    fn a_place_gone_back_to_is_its_tokens_the_last_one_and_bounded() {
        let (mine, theirs) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let mut back = WentBack::default();
        let place = |back: &WentBack, token, work| back.of(token, Uuid::from_u128(work)).map(|to| to.position);
        back.set(mine, Uuid::from_u128(5), Some(at(5, 100)));
        back.set(mine, Uuid::from_u128(5), Some(at(5, 200)));
        assert_eq!((place(&back, mine, 5), place(&back, theirs, 5)), (Some(200), None));
        back.set(mine, Uuid::from_u128(5), None);
        assert_eq!(place(&back, mine, 5), None);
        for work in 0..PLAYS_AT_MOST + 10 {
            back.set(mine, Uuid::from_u128(work as u128), Some(at(work, 100)));
        }
        assert_eq!((back.0.len(), place(&back, mine, 9)), (PLAYS_AT_MOST, None), "the oldest went");
    }
}
