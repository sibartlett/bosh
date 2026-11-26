//! Marking a work watched or unwatched by hand, and taking it off Continue
//! Watching (catalog.md#peoples-data, catalog.md#next-up): the one path the
//! server's own API and the Jellyfin-compatible API both take, so they
//! agree. Each change takes the profile's next number and goes out to
//! [`Catalog::people_changes`], for the event stream.
//!
//! A work marked watched part way through keeps its place: its resume
//! points from before the mark are held, out of Continue Watching and not
//! offered to resume, and marking it unwatched brings them back. A play
//! after the mark is a rewatch, resumed as usual.

use tokio::sync::broadcast;
use uuid::Uuid;

use crate::{Catalog, CatalogError, now_ms};

/// Changes kept for a receiver that falls behind.
pub(crate) const CHANGES_KEPT: usize = 1024;

/// What part of a profile's data on a work changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataField {
    Watched,
    Progress,
    Hidden,
}

impl DataField {
    /// As the event stream names it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Watched => "watched",
            Self::Progress => "progress",
            Self::Hidden => "hidden",
        }
    }
}

/// A change to a profile's data on a work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleChange {
    pub profile: Uuid,
    pub work: Uuid,
    /// The profile's number for the change (catalog.md#changes).
    pub seq: i64,
    pub fields: Vec<DataField>,
}

/// A profile's watched mark on a work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WatchedMark {
    pub watched: bool,
    pub times_watched: i64,
    /// Milliseconds since 1970.
    pub last_watched: Option<i64>,
}

/// The most times watched a mark may say.
pub const TIMES_AT_MOST: i64 = 1_000_000;

/// What to make a work's watched mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Watched: once more, now. A work already watched counts no more
    /// times, but a rewatch in progress is held as a place marked watched
    /// is.
    Watched,
    /// Not seen: never watched, and its place, if it was held, back.
    Unwatched,
    /// Exactly `mark`, as it was before a change: Undo. Refused unless the
    /// mark is still `after`, as that change left it, so Undo never takes
    /// back a play that finished it, or another mark, made since.
    Restore { mark: WatchedMark, after: WatchedMark },
}

impl Mark {
    /// The mark this makes of `was`; `rewatching` when a place has moved
    /// since it was last watched.
    fn applied_to(self, was: WatchedMark, now: i64, rewatching: bool) -> WatchedMark {
        match self {
            Self::Watched if was.watched && rewatching => WatchedMark { last_watched: Some(now), ..was },
            Self::Watched if was.watched => was,
            Self::Watched => WatchedMark {
                watched: true,
                times_watched: was.times_watched.saturating_add(1).min(TIMES_AT_MOST),
                last_watched: Some(now),
            },
            Self::Unwatched => WatchedMark::default(),
            Self::Restore { mark, .. } => mark,
        }
    }
}

/// What a mark did: the mark before and after. Undo gives both back
/// ([`Mark::Restore`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marked {
    pub was: WatchedMark,
    pub now: WatchedMark,
}

/// How far ahead of the clock a mark's date may be, for a clock put back
/// since it was made. Within it, a place played meanwhile is held until
/// then; marking it unwatched frees it.
const AHEAD_AT_MOST_MS: i64 = 24 * 60 * 60 * 1000;

impl Catalog {
    /// Each change to a profile's data on a work from now on.
    pub fn people_changes(&self) -> broadcast::Receiver<PeopleChange> {
        self.changes.subscribe()
    }

    pub(crate) fn changed(&self, change: PeopleChange) {
        // No one listening is fine: nothing needs telling.
        let _ = self.changes.send(change);
    }

    /// Marks `work` watched or unwatched for `profile`, or puts its mark
    /// back as it was; `None` if there's no such work. Nothing changes,
    /// and nothing is said, when the mark is already so. Marking by hand
    /// isn't a play: history is untouched.
    pub async fn mark_watched(&self, profile: Uuid, work: Uuid, mark: Mark) -> Result<Option<Marked>, CatalogError> {
        let now = now_ms(&self.context);
        if let Mark::Restore { mark: m, .. } = mark
            && (!(0..=TIMES_AT_MOST).contains(&m.times_watched)
                || m.last_watched.is_some_and(|t| !(0..=now.saturating_add(AHEAD_AT_MOST_MS)).contains(&t))
                // Every mark the server makes dates a watched work, and
                // only a watched one: a watched work with no date would
                // hold every later place.
                || m.watched != m.last_watched.is_some())
        {
            return Err(crate::invalid("restore", "That Undo can't be read: mark it again instead."));
        }
        let mut tx = self.db.write().await?;
        if !work_exists(&mut tx, work).await? {
            return Ok(None);
        }
        let was = sqlx::query!(
            r#"SELECT watched AS "watched!: bool", times_watched, last_watched FROM work_states
               WHERE profile_id = ?1 AND work_id = ?2"#,
            profile,
            work
        )
        .fetch_optional(&mut *tx)
        .await?
        .map(|r| WatchedMark { watched: r.watched, times_watched: r.times_watched, last_watched: r.last_watched })
        .unwrap_or_default();
        if let Mark::Restore { after, .. } = mark
            && after != was
        {
            return Err(crate::invalid(
                "restore",
                "It has changed since, so it can't be undone: mark it again instead.",
            ));
        }
        // A watched work with no date holds every place, as plays read it.
        let since = was.last_watched.unwrap_or(i64::MAX);
        let rewatching = mark == Mark::Watched
            && was.watched
            && sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM progress WHERE profile_id = ?1 AND work_id = ?2 AND updated > ?3)
                   AS "x!: bool""#,
                profile,
                work,
                since
            )
            .fetch_one(&mut *tx)
            .await?;
        let next = mark.applied_to(was, now, rewatching);
        if next == was {
            return Ok(Some(Marked { was, now: next }));
        }
        let seq = next_seq(&mut tx, profile).await?;
        sqlx::query!(
            "INSERT INTO work_states (profile_id, work_id, watched, times_watched, last_watched, seq)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (profile_id, work_id) DO UPDATE SET
                 watched = excluded.watched, times_watched = excluded.times_watched,
                 last_watched = excluded.last_watched, seq = excluded.seq",
            profile,
            work,
            next.watched,
            next.times_watched,
            next.last_watched,
            seq
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        // Its place may be held or back: what it resumes changes too.
        self.changed(PeopleChange { profile, work, seq, fields: vec![DataField::Watched, DataField::Progress] });
        Ok(Some(Marked { was, now: next }))
    }

    /// Takes `work` off `profile`'s Continue Watching until it's played
    /// again, or puts it back; its progress and watched mark stay. Whether
    /// it was off before, or `None` if there's no such work.
    pub async fn hide_from_continue(
        &self,
        profile: Uuid,
        work: Uuid,
        hidden: bool,
    ) -> Result<Option<bool>, CatalogError> {
        let mut tx = self.db.write().await?;
        if !work_exists(&mut tx, work).await? {
            return Ok(None);
        }
        let was = sqlx::query_scalar!(
            r#"SELECT hidden AS "hidden!: bool" FROM work_states WHERE profile_id = ?1 AND work_id = ?2"#,
            profile,
            work
        )
        .fetch_optional(&mut *tx)
        .await?
        .unwrap_or(false);
        if was == hidden {
            return Ok(Some(was));
        }
        let seq = next_seq(&mut tx, profile).await?;
        sqlx::query!(
            "INSERT INTO work_states (profile_id, work_id, hidden, seq) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (profile_id, work_id) DO UPDATE SET hidden = excluded.hidden, seq = excluded.seq",
            profile,
            work,
            hidden,
            seq
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.changed(PeopleChange { profile, work, seq, fields: vec![DataField::Hidden] });
        Ok(Some(was))
    }
}

async fn work_exists(tx: &mut sqlx::SqliteConnection, work: Uuid) -> Result<bool, CatalogError> {
    Ok(sqlx::query_scalar!(r#"SELECT 1 AS "x!: i64" FROM works WHERE id = ?1"#, work)
        .fetch_optional(&mut *tx)
        .await?
        .is_some())
}

/// The profile's next number for a change to its data.
pub(crate) async fn next_seq(tx: &mut sqlx::SqliteConnection, profile: Uuid) -> Result<i64, CatalogError> {
    Ok(sqlx::query_scalar!(
        r#"INSERT INTO profile_seq (profile_id, value) VALUES (?1, 1)
           ON CONFLICT (profile_id) DO UPDATE SET value = value + 1 RETURNING value AS "v!: i64""#,
        profile
    )
    .fetch_one(&mut *tx)
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marking_watched_twice_counts_once() {
        let was = WatchedMark { watched: true, times_watched: 2, last_watched: Some(5) };
        assert_eq!(Mark::Watched.applied_to(was, 9, false), was, "already so");
        assert_eq!(
            Mark::Watched.applied_to(was, 9, true),
            WatchedMark { last_watched: Some(9), ..was },
            "a rewatch held"
        );
        let fresh = Mark::Watched.applied_to(WatchedMark::default(), 9, false);
        assert_eq!(fresh, WatchedMark { watched: true, times_watched: 1, last_watched: Some(9) });
        assert_eq!(Mark::Unwatched.applied_to(was, 9, false), WatchedMark::default());
        let undo = Mark::Restore { mark: was, after: WatchedMark::default() };
        assert_eq!(undo.applied_to(WatchedMark::default(), 9, false), was);
        let most = WatchedMark { watched: false, times_watched: TIMES_AT_MOST, last_watched: None };
        assert_eq!(Mark::Watched.applied_to(most, 9, false).times_watched, TIMES_AT_MOST);
    }
}
