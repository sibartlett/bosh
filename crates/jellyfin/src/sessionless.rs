//! A place an app reports with no session of playback's alive: its session
//! ended while it was paused, it never asked `PlaybackInfo`, or the server
//! has started again since (jellyfin.md#watch-state).

use std::collections::VecDeque;

use catalog::{Catalog, CatalogError, PlayedTo, Viewing};
use uuid::Uuid;

use crate::play::PLAYS_AT_MOST;
use crate::{Caller, Jellyfin};

/// How long a work marked watched stays so for a report past 90 % with no
/// play to say otherwise: the same viewing, not another.
const WATCHED_AGAIN_AFTER_MS: i64 = 6 * 60 * 60 * 1000;

/// The viewings already counted of plays the server doesn't know, by their
/// token and work, the last reported last: the place each went back to goes
/// at its end.
#[derive(Default)]
pub(crate) struct Unknown(VecDeque<(Uuid, Uuid, Viewing)>);

impl Unknown {
    /// The token's viewing of `work` that has counted, begun here if it isn't
    /// known.
    fn counted(&mut self, token: Uuid, work: Uuid) -> Viewing {
        let viewing = self.forget(token, work).unwrap_or_else(Viewing::counted);
        self.0.push_back((token, work, viewing.clone()));
        if self.0.len() > PLAYS_AT_MOST {
            self.0.pop_front();
        }
        viewing
    }

    fn forget(&mut self, token: Uuid, work: Uuid) -> Option<Viewing> {
        let at = self.0.iter().position(|(whose, what, _)| (*whose, *what) == (token, work))?;
        self.0.remove(at).map(|(_, _, viewing)| viewing)
    }
}

/// The app's play of the work, as last reported, and whether the report
/// names it.
pub(crate) struct Last<'a> {
    pub(crate) viewing: &'a Viewing,
    pub(crate) position: i64,
    pub(crate) named: bool,
}

/// Writes where `caller` got to in `work`, by the catalog's rules, in its
/// `last` play's viewing; with none, in the one that marked it watched not
/// long ago. Whether it was written: the work may be gone.
pub(crate) async fn keep(
    jellyfin: &Jellyfin,
    caller: &Caller,
    work: Uuid,
    copy: Option<Uuid>,
    position: i64,
    last: Option<Last<'_>>,
) -> Result<bool, CatalogError> {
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
    let data = catalog.people_data(profile, &[work]).await?;
    let now = jellyfin.inner.context.now_ms();
    let counted = data
        .get(&work)
        .is_some_and(|d| d.watched && d.last_watched.is_some_and(|at| now - at < WATCHED_AGAIN_AFTER_MS));
    // A play not named that counted long ago may be over, and the app playing
    // the title again from a copy it keeps; not while it says only its end.
    let past = |position| catalog::past_watched(position, played.duration, played.credits);
    let going_on = |last: &Last<'_>| {
        last.named || counted || !last.viewing.has_counted() || (past(position) && past(last.position))
    };
    if let Some(Last { viewing, .. }) = last.filter(going_on) {
        return write(catalog, viewing.clone(), played).await;
    }
    let viewing = {
        let mut plays = jellyfin.plays();
        match counted {
            true => plays.unknown.counted(token, work),
            false => {
                plays.unknown.forget(token, work);
                Viewing::default()
            }
        }
    };
    write(catalog, viewing, played).await
}

/// Writes the place in a task of its own: an app that hangs up meanwhile
/// leaves neither the place nor its viewing half written.
async fn write(catalog: &Catalog, viewing: Viewing, played: PlayedTo) -> Result<bool, CatalogError> {
    let catalog = catalog.clone();
    let written = tokio::spawn(async move { catalog.played_in(&viewing, &played).await });
    match written.await {
        Ok(kept) => kept.map(|_| true),
        Err(err) => {
            tracing::warn!("writing a position failed: {err}");
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewings_of_unknown_plays_are_bounded() {
        let token = Uuid::from_u128(7);
        let mut unknown = Unknown::default();
        for work in 0..PLAYS_AT_MOST + 10 {
            unknown.counted(token, Uuid::from_u128(work as u128));
            // One still reported on is as new as any.
            unknown.counted(token, Uuid::from_u128(0));
        }
        assert_eq!(unknown.0.len(), PLAYS_AT_MOST);
        assert!(unknown.forget(token, Uuid::from_u128(9)).is_none(), "the oldest went");
        assert!(unknown.forget(token, Uuid::from_u128(0)).is_some());
    }
}
