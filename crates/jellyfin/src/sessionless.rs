//! A place an app reports with no session of playback's alive: its session
//! ended while it was paused, it never asked `PlaybackInfo`, or the server
//! has started again since (jellyfin.md#watch-state).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use catalog::{Catalog, CatalogError, Kept, PlayedTo, Viewing};
use tokio::sync::OwnedMutexGuard;
use uuid::Uuid;

use crate::play::{PLAYS_AT_MOST, Plays};
use crate::sessions::lock;
use crate::{Caller, Jellyfin};

/// How long a work marked watched stays so for a report past 90 % with no
/// play to say otherwise: the same viewing, not another.
const WATCHED_AGAIN_AFTER_MS: i64 = 6 * 60 * 60 * 1000;

/// The viewings already counted of plays the server doesn't know, by their
/// token and work, the last reported last: the place each went back to goes
/// at its end.
#[derive(Default)]
pub(crate) struct Unknown {
    viewings: VecDeque<(Uuid, Uuid, Viewing)>,
    /// Held from judging which viewing a place is in until it's written.
    turn: Arc<tokio::sync::Mutex<()>>,
}

impl Unknown {
    /// The token's viewing of `work` that has counted, begun here if it isn't
    /// known.
    fn counted(&mut self, token: Uuid, work: Uuid) -> Viewing {
        let viewing = self.forget(token, work).unwrap_or_else(Viewing::counted);
        self.viewings.push_back((token, work, viewing.clone()));
        if self.viewings.len() > PLAYS_AT_MOST {
            self.viewings.pop_front();
        }
        viewing
    }

    fn forget(&mut self, token: Uuid, work: Uuid) -> Option<Viewing> {
        let at = self.viewings.iter().position(|(whose, what, _)| (*whose, *what) == (token, work))?;
        self.viewings.remove(at).map(|(_, _, viewing)| viewing)
    }
}

/// The app's play of the work, as last reported, and whether the report
/// names it.
pub(crate) struct Last {
    pub(crate) viewing: Viewing,
    pub(crate) position: i64,
    pub(crate) named: bool,
}

/// A position in the version the app named, or the first one it can see.
pub(crate) async fn position_in(
    jellyfin: &Jellyfin,
    caller: &Caller,
    work: Uuid,
    copy: Option<Uuid>,
    position: i64,
) -> Result<Option<PlayedTo>, CatalogError> {
    let catalog = &jellyfin.inner.catalog;
    let Some(found) = catalog.work_to_play(&caller.limits.access, work).await? else { return Ok(None) };
    let copy = match copy {
        Some(id) => found.copies.iter().find(|c| c.id == id),
        None => found.copies.first(),
    };
    let Some(copy) = copy else { return Ok(None) };
    Ok(Some(PlayedTo {
        profile: caller.token.profile,
        work,
        copy: copy.id,
        edition_key: copy.edition_key.clone(),
        position,
        duration: copy.duration,
        // Past the credits marker counts as past 90 % does
        // (playback.md#progress-and-markers).
        credits: catalog.timeline_of(copy.id, None).await?.credits_from(copy.duration),
    }))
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
    last: Option<Last>,
) -> Result<bool, CatalogError> {
    let Some(played) = position_in(jellyfin, caller, work, copy, position).await? else { return Ok(false) };
    let token = caller.token.id;
    let now = jellyfin.inner.context.now_ms();
    // In a task of its own: an app that hangs up meanwhile, waiting its turn
    // or being written, leaves neither the place nor its viewing half written.
    let jellyfin = jellyfin.clone();
    let written = tokio::spawn(async move {
        let (catalog, plays) = (&jellyfin.inner.catalog, &jellyfin.inner.plays);
        judge(catalog, plays, token, played, last, now).await?.write(catalog).await
    });
    match written.await {
        Ok(kept) => kept.map(|_| true),
        Err(err) => {
            tracing::warn!("writing a position failed: {err}");
            Ok(false)
        }
    }
}

/// A place, and the viewing it's in. No other is judged until it's written
/// or let go: two reports of an end at the same instant, from one sign-in or
/// two, would each find the work not yet counted, and count it twice.
struct Judged {
    played: PlayedTo,
    viewing: Viewing,
    _turn: OwnedMutexGuard<()>,
}

/// Which viewing `played`, reported at `now` by the app of `token`, is in.
async fn judge(
    catalog: &Catalog,
    plays: &Mutex<Plays>,
    token: Uuid,
    played: PlayedTo,
    last: Option<Last>,
    now: i64,
) -> Result<Judged, CatalogError> {
    let turn = lock(plays).unknown.turn.clone();
    let turn = turn.lock_owned().await;
    let work = played.work;
    let data = catalog.people_data(played.profile, &[work]).await?;
    let counted = data
        .get(&work)
        .is_some_and(|d| d.watched && d.last_watched.is_some_and(|at| now - at < WATCHED_AGAIN_AFTER_MS));
    // A play not named that counted long ago may be over, and the app playing
    // the title again from a copy it keeps; not while it says only its end.
    let past = |position| catalog::past_watched(position, played.duration, played.credits);
    let going_on = |last: &Last| {
        last.named || counted || !last.viewing.has_counted() || (past(played.position) && past(last.position))
    };
    let viewing = match last.filter(going_on) {
        Some(last) => last.viewing,
        None if counted => lock(plays).unknown.counted(token, work),
        None => {
            lock(plays).unknown.forget(token, work);
            Viewing::default()
        }
    };
    Ok(Judged { played, viewing, _turn: turn })
}

impl Judged {
    async fn write(self, catalog: &Catalog) -> Result<Kept, CatalogError> {
        catalog.played_in(&self.viewing, &self.played).await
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
        assert_eq!(unknown.viewings.len(), PLAYS_AT_MOST);
        assert!(unknown.forget(token, Uuid::from_u128(9)).is_none(), "the oldest went");
        assert!(unknown.forget(token, Uuid::from_u128(0)).is_some());
    }

    /// Two ends of a play the server doesn't know, the second reported
    /// between the first's being judged and its being written.
    #[tokio::test]
    async fn two_ends_reported_at_once_count_once() {
        const LENGTH: i64 = 1_800_000;
        let [account, profile, work, copy, token] = [1, 2, 3, 4, 5].map(Uuid::from_u128);
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        let context = context::Context::new(clock, Arc::new(context::SeededRandom::new(3)));
        let mut tx = db.write().await.unwrap();
        for sql in [
            "INSERT INTO accounts (id, name, created) VALUES (?1, 'sam', 0)",
            "INSERT INTO profiles (id, account_id, name, role, main, created) VALUES (?2, ?1, 'Sam', 1, 1, 0)",
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?3, 'movie', ?3, 'en', 'Alpha', 'alpha', 'provider', 0)",
            "INSERT INTO copies (id, work_id, origin, added, seq) VALUES (?4, ?3, 'scanned', 0, 0)",
        ] {
            let query = sqlx::query(sql).bind(account).bind(profile).bind(work).bind(copy);
            query.execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        let catalog = Catalog::new(context.clone(), db);
        let played = PlayedTo {
            profile,
            work,
            copy,
            edition_key: String::new(),
            position: LENGTH,
            duration: Some(LENGTH),
            credits: None,
        };
        let plays = Mutex::new(Plays::default());
        let end = || judge(&catalog, &plays, token, played.clone(), None, context.now_ms());
        let times = async || catalog.people_data(profile, &[work]).await.unwrap()[&work].times_watched;

        let first = end().await.unwrap();
        let mut second = std::pin::pin!(end());
        // It would have read as much as each of these, were it not waiting.
        let reads = async {
            for _ in 0..50 {
                catalog.people_data(profile, &[work]).await.unwrap();
            }
        };
        tokio::select! {
            biased;
            _ = &mut second => panic!("judged before the first was written"),
            () = reads => {}
        }
        assert_eq!(first.write(&catalog).await.unwrap(), Kept::Watched);
        assert_eq!(times().await, 1);
        assert_eq!(second.await.unwrap().write(&catalog).await.unwrap(), Kept::Watched);
        assert_eq!(times().await, 1);

        // One let go holds back none after it.
        drop(end().await.unwrap());
        end().await.unwrap();
    }
}
