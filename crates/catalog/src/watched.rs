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

use crate::{Catalog, CatalogError};

/// Changes kept for a receiver that falls behind.
pub(crate) const CHANGES_KEPT: usize = 1024;
/// The most works one change names: a long show marked is a few, each
/// small enough for a Jellyfin app's message.
const WORKS_PER_CHANGE: usize = 500;

/// What part of a profile's data on a work changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataField {
    Watched,
    Progress,
    Hidden,
    /// In My List or not.
    Listed,
    Following,
    /// The profile's own rating.
    Rating,
}

impl DataField {
    /// As the event stream names it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Watched => "watched",
            Self::Progress => "progress",
            Self::Hidden => "hidden",
            Self::Listed => "my_list",
            Self::Following => "following",
            Self::Rating => "rating",
        }
    }
}

/// A change to a profile's data on a work, or on several at once (a
/// season or a show marked, a move-in's states brought): a few messages
/// however many, so a long show marked doesn't overrun what a receiver
/// keeps ([`CHANGES_KEPT`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeopleChange {
    pub profile: Uuid,
    pub work: Uuid,
    /// The profile's number for the change (catalog.md#changes).
    pub seq: i64,
    /// What of `work` changed.
    pub fields: Vec<DataField>,
    /// The other works changed with it, each with its number and what of
    /// it changed.
    pub more: Vec<(Uuid, i64, Vec<DataField>)>,
}

impl PeopleChange {
    /// A change to one work.
    pub fn one(profile: Uuid, work: Uuid, seq: i64, fields: Vec<DataField>) -> Self {
        Self { profile, work, seq, fields, more: Vec::new() }
    }

    /// Changes to `works` alike, in order, a few messages however many
    /// ([`WORKS_PER_CHANGE`] works each).
    pub(crate) fn grouped(profile: Uuid, works: &[(Uuid, i64)], fields: &[DataField]) -> Vec<Self> {
        Self::chunked(profile, works.iter().map(|&(work, seq)| (work, seq, fields.to_vec())).collect())
    }

    /// Changes to `works`, each with what of it changed, in order, a few
    /// messages however many ([`WORKS_PER_CHANGE`] works each).
    pub(crate) fn chunked(profile: Uuid, works: Vec<(Uuid, i64, Vec<DataField>)>) -> Vec<Self> {
        let mut changes = Vec::with_capacity(works.len().div_ceil(WORKS_PER_CHANGE));
        let mut works = works.into_iter();
        while let Some((work, seq, fields)) = works.next() {
            let more = works.by_ref().take(WORKS_PER_CHANGE - 1).collect();
            changes.push(Self { profile, work, seq, fields, more });
        }
        changes
    }

    /// Each work it changed, with its number: `work` first.
    pub fn works(&self) -> impl Iterator<Item = (Uuid, i64)> + '_ {
        std::iter::once((self.work, self.seq)).chain(self.more.iter().map(|(work, seq, _)| (*work, *seq)))
    }

    /// Each work it changed, with its number and what of it changed:
    /// `work` first.
    pub fn works_and_fields(&self) -> impl Iterator<Item = (Uuid, i64, &[DataField])> + '_ {
        std::iter::once((self.work, self.seq, self.fields.as_slice()))
            .chain(self.more.iter().map(|(work, seq, fields)| (*work, *seq, fields.as_slice())))
    }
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
    /// A sync tool's mark, in milliseconds since 1970. It can correct
    /// the date of an existing mark without counting another viewing.
    WatchedAt(i64),
    /// Not seen: never watched, and its place, if it was held, back.
    Unwatched,
    /// Exactly `mark`, as it was before a change: Undo. Refused unless the
    /// mark is still `after`, as that change left it, and has changed no
    /// more than `changes` times ([`Marked::changes`]), so Undo never takes
    /// back a play that finished it, or another mark, made since, even one
    /// that brought it back to `after`. A date ahead of the clock is put
    /// back as now, and the places it held are dated now too, so they stay
    /// held.
    Restore { mark: WatchedMark, after: WatchedMark, changes: i64 },
}

impl Mark {
    /// The mark this makes of `was`; `rewatching` when a place has moved
    /// since it was last watched. A date Undo puts back is no later than
    /// `now`.
    fn applied_to(self, was: WatchedMark, now: i64, rewatching: bool) -> WatchedMark {
        let watched_at = |at| WatchedMark {
            watched: true,
            times_watched: if was.watched {
                was.times_watched
            } else {
                was.times_watched.saturating_add(1).min(TIMES_AT_MOST)
            },
            last_watched: Some(at),
        };
        match self {
            Self::Watched if was.watched && !rewatching => was,
            Self::Watched => watched_at(now),
            Self::WatchedAt(at) => watched_at(at.clamp(0, now.max(0))),
            Self::Unwatched => WatchedMark::default(),
            Self::Restore { mark, .. } => WatchedMark { last_watched: mark.last_watched.map(|at| at.min(now)), ..mark },
        }
    }
}

/// What a mark did: the mark before and after, and how many times it has
/// changed after. Undo gives them back ([`Mark::Restore`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marked {
    pub was: WatchedMark,
    pub now: WatchedMark,
    pub changes: i64,
}

/// How far ahead of the clock an Undo's date may be, for a clock put back
/// since its mark was made. It's put back as now, so a place played
/// meanwhile is never held by a date still to come, and the places dated
/// after now that it held are dated now, so they stay held.
const AHEAD_AT_MOST_MS: i64 = 24 * 60 * 60 * 1000;

impl Catalog {
    /// Each change to a profile's data on a work from now on.
    pub fn people_changes(&self) -> broadcast::Receiver<PeopleChange> {
        self.changes.subscribe()
    }

    /// The profile's change number for its data now (catalog.md#changes):
    /// what [`Catalog::people_changed_since`] counts from.
    pub async fn profile_change_number(&self, profile: Uuid) -> Result<i64, CatalogError> {
        Ok(sqlx::query_scalar!(r#"SELECT value AS "v!: i64" FROM profile_seq WHERE profile_id = ?1"#, profile)
            .fetch_optional(self.db.read())
            .await?
            .unwrap_or(0))
    }

    /// The works whose data `profile` changed after its change `since`
    /// (their state, or where it is in them), the latest first, `at_most`
    /// of them: for one who missed some of [`Catalog::people_changes`].
    /// A work whose latest change is among `told` (works and the numbers
    /// it was told of them by, as they came) isn't among them: what it
    /// holds is what it was told.
    pub async fn people_changed_since(
        &self,
        profile: Uuid,
        since: i64,
        told: &[(Uuid, i64)],
        at_most: u32,
    ) -> Result<Vec<Uuid>, CatalogError> {
        let told: Vec<(String, i64)> = told.iter().map(|(work, seq)| (work.simple().to_string(), *seq)).collect();
        let told = serde_json::to_string(&told).unwrap_or_else(|_| "[]".into());
        Ok(sqlx::query_scalar!(
            r#"SELECT work_id AS "work!: Uuid" FROM (
                   SELECT work_id, seq FROM work_states WHERE profile_id = ?1 AND seq > ?2
                   UNION ALL SELECT work_id, seq FROM progress WHERE profile_id = ?1 AND seq > ?2)
               GROUP BY work_id HAVING (work_id, MAX(seq)) NOT IN (
                   SELECT unhex(value ->> '$[0]'), value ->> '$[1]' FROM json_each(?4))
               ORDER BY MAX(seq) DESC LIMIT ?3"#,
            profile,
            since,
            at_most,
            told
        )
        .fetch_all(self.db.read())
        .await?)
    }

    /// Sends `change` to those listening as if it were made, with nothing
    /// written: for a listener's tests, of one that falls behind.
    #[cfg(feature = "test-util")]
    pub fn send_people_change(&self, change: PeopleChange) {
        self.changed(change);
    }

    pub(crate) fn changed(&self, change: PeopleChange) {
        // No one listening is fine: nothing needs telling.
        let _ = self.changes.send(change);
    }

    /// Puts back every watched date ahead of the clock by up to a day
    /// ([`AHEAD_AT_MOST_MS`], as far as Undo takes one), at start: one written before a
    /// clock was put back (a mark, a play that finished, an older Undo),
    /// which would hold new plays out of Continue Watching until the clock
    /// caught up. Further ahead is left: a clock that's wrong at start (a
    /// computer without a battery, before it has the time) mustn't rewrite
    /// every mark. The mark is put back to just before now, the places it
    /// held (dated up to it) to that too, so they stay held, and the places
    /// played after it to now, so they're still after it. Each is
    /// numbered, so a client that syncs by number reads it again. How many
    /// marks were put back.
    pub async fn date_no_mark_ahead(&self) -> Result<u64, CatalogError> {
        let now = self.context.now_ms();
        let (before, furthest) = (now.saturating_sub(1), now.saturating_add(AHEAD_AT_MOST_MS));
        let mut tx = self.db.write().await?;
        let ahead = sqlx::query!(
            r#"SELECT profile_id AS "profile!: Uuid", work_id AS "work!: Uuid", last_watched AS "at!: i64"
               FROM work_states WHERE last_watched > ?1 AND last_watched <= ?2"#,
            now,
            furthest
        )
        .fetch_all(&mut *tx)
        .await?;
        for mark in &ahead {
            let seq = next_seq(&mut tx, mark.profile).await?;
            sqlx::query!(
                "UPDATE work_states SET last_watched = ?3, seq = ?4 WHERE profile_id = ?1 AND work_id = ?2",
                mark.profile,
                mark.work,
                before,
                seq
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!(
                "UPDATE progress SET updated = CASE WHEN updated <= ?4 THEN ?3 ELSE ?5 END, seq = ?6
                 WHERE profile_id = ?1 AND work_id = ?2 AND updated > ?3 AND updated <= ?7",
                mark.profile,
                mark.work,
                before,
                mark.at,
                now,
                seq,
                furthest
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        if let Some(far) =
            sqlx::query_scalar!(r#"SELECT COUNT(*) AS "n!: i64" FROM work_states WHERE last_watched > ?1"#, furthest)
                .fetch_one(self.db.read())
                .await
                .ok()
                .filter(|n| *n > 0)
        {
            tracing::warn!(
                marks = far,
                "watched dates more than a day ahead of the clock are left: is the clock right?"
            );
        }
        Ok(u64::try_from(ahead.len()).unwrap_or(u64::MAX))
    }

    /// Marks `work` watched or unwatched for `profile`, or puts its mark
    /// back as it was; `None` if there's no such work. Nothing changes,
    /// and nothing is said, when the mark is already so. Marking by hand
    /// isn't a play: history is untouched.
    pub async fn mark_watched(&self, profile: Uuid, work: Uuid, mark: Mark) -> Result<Option<Marked>, CatalogError> {
        let now = self.context.now_ms();
        check_restore(mark, now)?;
        let mut tx = self.db.write().await?;
        let Some((marked, seq)) = mark_in(&mut tx, profile, work, mark, now).await? else {
            return Ok(None);
        };
        tx.commit().await?;
        if let Some(seq) = seq {
            // Its place may be held or back: what it resumes changes too.
            self.changed(PeopleChange::one(profile, work, seq, vec![DataField::Watched, DataField::Progress]));
        }
        Ok(Some(marked))
    }

    /// Marks each of `marks`' works for `profile` at once, in one change
    /// (a season or a show marked, or its Undo): each as
    /// [`Catalog::mark_watched`] would. An Undo of one whose mark has
    /// changed since is left as it is, so Undo never takes back what
    /// happened after; a work that's gone is left out. What each did.
    /// The changes go out as a few messages.
    pub async fn mark_many(&self, profile: Uuid, marks: &[(Uuid, Mark)]) -> Result<Vec<(Uuid, Marked)>, CatalogError> {
        self.mark_batch(profile, marks, false).await
    }

    /// Marks `marks`' works for `profile` together, all or none (a double
    /// episode's two, which play as one): each as [`Catalog::mark_watched`]
    /// would, but an Undo of any whose mark has changed since refuses them
    /// all. One that's gone is left out.
    pub async fn mark_together(
        &self,
        profile: Uuid,
        marks: &[(Uuid, Mark)],
    ) -> Result<Vec<(Uuid, Marked)>, CatalogError> {
        self.mark_batch(profile, marks, true).await
    }

    async fn mark_batch(
        &self,
        profile: Uuid,
        marks: &[(Uuid, Mark)],
        together: bool,
    ) -> Result<Vec<(Uuid, Marked)>, CatalogError> {
        let now = self.context.now_ms();
        for (_, mark) in marks {
            check_restore(*mark, now)?;
        }
        let mut tx = self.db.write().await?;
        let mut done = Vec::with_capacity(marks.len());
        let mut changes = Vec::new();
        for (work, mark) in marks {
            match mark_in(&mut tx, profile, *work, *mark, now).await {
                Ok(Some((marked, seq))) => {
                    done.push((*work, marked));
                    changes.extend(seq.map(|seq| (*work, seq)));
                }
                // Gone.
                Ok(None) => {}
                // Changed since: what happened after stays.
                Err(CatalogError::Invalid { why: "catalog.invalid.undoChanged", .. }) if !together => {}
                Err(err) => return Err(err),
            }
        }
        tx.commit().await?;
        // A few messages for them all.
        for change in PeopleChange::grouped(profile, &changes, &[DataField::Watched, DataField::Progress]) {
            self.changed(change);
        }
        Ok(done)
    }

    /// Takes `work` off `profile`'s Continue Watching until it's played
    /// again, or puts it back; its progress and watched mark stay. An
    /// episode's card is its show's, so an episode takes its show off (and
    /// puts it back). Whether it was off before, or `None` if there's no
    /// such work.
    pub async fn hide_from_continue(
        &self,
        profile: Uuid,
        work: Uuid,
        hidden: bool,
    ) -> Result<Option<bool>, CatalogError> {
        let mut tx = self.db.write().await?;
        let Some(work) = sqlx::query_scalar!(
            r#"SELECT CASE WHEN kind = 'episode' THEN root_id ELSE id END AS "work!: Uuid" FROM works WHERE id = ?1"#,
            work
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(None);
        };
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
        self.changed(PeopleChange::one(profile, work, seq, vec![DataField::Hidden]));
        Ok(Some(was))
    }
}

/// Refuses an Undo whose mark the server never made.
fn check_restore(mark: Mark, now: i64) -> Result<(), CatalogError> {
    if let Mark::Restore { mark: m, .. } = mark
        && (!(0..=TIMES_AT_MOST).contains(&m.times_watched)
            || m.last_watched.is_some_and(|t| !(0..=now.saturating_add(AHEAD_AT_MOST_MS)).contains(&t))
            // Every mark the server makes dates a watched work, and
            // only a watched one: a watched work with no date would
            // hold every later place.
            || m.watched != m.last_watched.is_some())
    {
        return Err(crate::invalid("restore", "catalog.invalid.undoUnreadable"));
    }
    Ok(())
}

/// Marks `work` in `tx`: what it did, and the profile's number for the
/// change when there was one; `None` if there's no such work.
async fn mark_in(
    tx: &mut sqlx::SqliteConnection,
    profile: Uuid,
    work: Uuid,
    mark: Mark,
    now: i64,
) -> Result<Option<(Marked, Option<i64>)>, CatalogError> {
    if !work_exists(&mut *tx, work).await? {
        return Ok(None);
    }
    let (was, changes) = sqlx::query!(
        r#"SELECT watched AS "watched!: bool", times_watched, last_watched, mark_changes FROM work_states
           WHERE profile_id = ?1 AND work_id = ?2"#,
        profile,
        work
    )
    .fetch_optional(&mut *tx)
    .await?
    .map(|r| {
        (
            WatchedMark { watched: r.watched, times_watched: r.times_watched, last_watched: r.last_watched },
            r.mark_changes,
        )
    })
    .unwrap_or_default();
    if let Mark::Restore { after, changes: then, .. } = mark
        && (after != was || then != changes)
    {
        return Err(crate::invalid("restore", "catalog.invalid.undoChanged"));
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
        return Ok(Some((Marked { was, now: next, changes }, None)));
    }
    let seq = next_seq(&mut *tx, profile).await?;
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
    // Moving a mark back mustn't turn a held place into a rewatch.
    // A first mark holds the current places. When correcting an
    // existing mark, keep any rewatch newer than both dates.
    let hold_through = match mark {
        Mark::Restore { mark, .. } => mark.last_watched,
        Mark::WatchedAt(_) => Some(was.last_watched.unwrap_or(now)),
        _ => None,
    };
    if let (Some(date), Some(through)) = (next.last_watched, hold_through)
        && date < through
    {
        sqlx::query!(
            "UPDATE progress SET updated = ?3, seq = ?5
             WHERE profile_id = ?1 AND work_id = ?2 AND updated > ?3 AND updated <= ?4",
            profile,
            work,
            date,
            through,
            seq
        )
        .execute(&mut *tx)
        .await?;
    }
    // Counted as it's written (the migration's trigger).
    let changes = sqlx::query_scalar!(
        "SELECT mark_changes FROM work_states WHERE profile_id = ?1 AND work_id = ?2",
        profile,
        work
    )
    .fetch_one(&mut *tx)
    .await?;
    Ok(Some((Marked { was, now: next, changes }, Some(seq))))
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
    fn many_changes_go_out_in_order_a_few_hundred_at_a_time() {
        let works: Vec<(Uuid, i64)> = (1..=1201).map(|n| (Uuid::from_u128(n), i64::try_from(n).unwrap())).collect();
        let grouped = PeopleChange::grouped(Uuid::from_u128(0), &works, &[DataField::Watched]);
        assert_eq!(grouped.iter().map(|c| c.works().count()).collect::<Vec<_>>(), [500, 500, 201]);
        let all: Vec<(Uuid, i64)> = grouped.iter().flat_map(PeopleChange::works).collect();
        assert_eq!(all, works, "each once, in order");
        assert!(PeopleChange::grouped(Uuid::from_u128(0), &[], &[DataField::Watched]).is_empty());
    }

    #[test]
    fn changes_grouped_keep_what_changed_of_each_work() {
        let works = vec![
            (Uuid::from_u128(1), 1, vec![DataField::Watched]),
            (Uuid::from_u128(2), 2, vec![DataField::Rating]),
            (Uuid::from_u128(3), 3, vec![DataField::Progress, DataField::Rating]),
        ];
        let grouped = PeopleChange::chunked(Uuid::from_u128(0), works.clone());
        assert_eq!(grouped.len(), 1, "one message");
        let each: Vec<(Uuid, i64, Vec<DataField>)> =
            grouped[0].works_and_fields().map(|(work, seq, fields)| (work, seq, fields.to_vec())).collect();
        assert_eq!(each, works);
    }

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
        let undo = Mark::Restore { mark: was, after: WatchedMark::default(), changes: 0 };
        assert_eq!(undo.applied_to(WatchedMark::default(), 9, false), was);
        // A date ahead of the clock, for a clock put back, is put back as now.
        assert_eq!(undo.applied_to(WatchedMark::default(), 4, false), WatchedMark { last_watched: Some(4), ..was });
        let most = WatchedMark { watched: false, times_watched: TIMES_AT_MOST, last_watched: None };
        assert_eq!(Mark::Watched.applied_to(most, 9, false).times_watched, TIMES_AT_MOST);
    }
}
