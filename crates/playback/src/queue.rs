//! The playback queue (playback.md#the-queue): what plays after this, one
//! per playback session, held by the server so the player, a remote, a
//! cast and a Jellyfin app all see and change the same one.
//!
//! A queue has what plays now, then **Up next** (the entries added by
//! hand, and those of a list played shuffled or in another order than its
//! own), then its **source**: what the session was started from, which
//! carries on once Up next is played. Entries have ids of their own, so the
//! same title can be in twice, and moves and removals name the entry, never
//! a place in the list.
//!
//! Queues live in memory with the sessions: a session replaced hands its
//! queue to the one replacing it (the next title, a quality step, a cast
//! the browser moved to), and a session that ends any other way leaves its
//! queue with its device for the profile for [`KEPT_FOR`], for the device's
//! next session to pick up. A restart forgets them.
//!
//! What's queued is checked against the session's profile, whoever adds
//! it, and a title the profile stops seeing is left out of what's shown at
//! once and skipped when reached: never named.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use catalog::{Access, ListKind, QueueTitle};
use uuid::Uuid;

use crate::sessions::{FORGOTTEN_AFTER, LimitsUnread, Playback};

/// Entries Up next holds at most.
pub const QUEUE_AT_MOST: usize = 500;
/// Titles one add puts in at most: a list past that adds its first ones.
pub const ADD_AT_MOST: usize = 100;
/// How soon after a session ends one naming it is still a hand-over (a
/// cast's next try, a move), whose autoplay's run goes on.
const HANDED_OVER_WITHIN: Duration = Duration::from_secs(30);
/// How many of the sessions that held a queue before still lead a change
/// to it: one takes over from another seldom, and a change is sent at once.
const HELD_BEFORE_AT_MOST: usize = 8;
/// Changes a profile makes to queues a second at most.
const CHANGES_A_SECOND: usize = 10;
/// Profiles whose changes are counted at most.
const COUNTED_AT_MOST: usize = 4096;
/// How long a queue whose session ended stays with its device for the
/// profile: as long as the session is remembered.
pub const KEPT_FOR: Duration = FORGOTTEN_AFTER;
/// How many of the source's next titles the queue shows.
pub const SOURCE_SHOWN: usize = 3;
/// Titles autoplayed in a row, with nothing touched, before the next waits
/// for a press ("Still watching?").
pub const STILL_WATCHING_AFTER: u32 = 3;
/// How long before the end, with no credits marker, what plays next is
/// named in a report's answer.
pub const NEXT_BEFORE_END_MS: i64 = 30_000;
/// The players' count before autoplay plays it, in seconds.
pub const AUTOPLAY_COUNT_S: u32 = 10;

/// What a queue holds: films and episodes, or (with music) tracks, never
/// both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueKind {
    Video,
    Audio,
}

impl QueueKind {
    /// The kind of queue a work of `kind` plays in, if any: a movie or an
    /// episode, video; a track, audio.
    pub fn of(kind: &str) -> Option<Self> {
        match kind {
            "movie" | "episode" => Some(Self::Video),
            "track" => Some(Self::Audio),
            _ => None,
        }
    }
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Film,
    Episode,
    Track,
}

/// Who added an entry, for the queue's view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedBy {
    pub profile: Uuid,
    /// The device's name, as it's shown.
    pub device: String,
}

/// A title in a queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: Uuid,
    pub work: Uuid,
    pub kind: EntryKind,
    pub title: String,
    /// An episode's show, season and number.
    pub show: Option<String>,
    pub show_id: Option<Uuid>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    /// The last episode its file holds, for two in one.
    pub last_episode: Option<i64>,
    pub duration_ms: Option<i64>,
    pub added_by: Option<AddedBy>,
    /// Put in to follow a list's first title (shuffled, or in another order
    /// than its own), not added by hand: the next list played takes its place.
    pub from_list: bool,
}

impl Entry {
    fn of(id: Uuid, title: &QueueTitle, added_by: Option<AddedBy>) -> Self {
        Self {
            id,
            work: title.id,
            kind: match title.kind.as_str() {
                "episode" => EntryKind::Episode,
                "track" => EntryKind::Track,
                _ => EntryKind::Film,
            },
            title: title.title.clone(),
            show: title.show.clone(),
            show_id: title.show_id,
            season: title.season,
            episode: title.episode,
            last_episode: title.last_episode,
            duration_ms: title.duration,
            added_by,
            from_list: false,
        }
    }

    /// The kind of queue it plays in.
    fn queue_kind(&self) -> QueueKind {
        match self.kind {
            EntryKind::Film | EntryKind::Episode => QueueKind::Video,
            EntryKind::Track => QueueKind::Audio,
        }
    }

    /// As the catalog reads its title now.
    fn refreshed(&mut self, title: &QueueTitle) {
        let added_by = self.added_by.take();
        *self = Self { from_list: self.from_list, ..Self::of(self.id, title, added_by) };
    }
}

/// What a session's source is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Show,
    Playlist,
    Collection,
    BoxSet,
}

impl SourceKind {
    /// Whether it's a list of titles, as a show isn't: played, it takes the
    /// place of the list before it.
    fn is_list(self) -> bool {
        self != Self::Show
    }
}

/// What a session was started from: a show, a playlist or a collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceRef {
    pub kind: SourceKind,
    pub id: Uuid,
    /// Where in a playlist or a collection the title played is, when it
    /// was started from one of its items: a title can be in one twice, and
    /// the source carries on after this one.
    pub at: Option<usize>,
}

/// The source as the queue shows it: its next titles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceView {
    pub kind: SourceKind,
    pub id: Uuid,
    pub title: String,
    pub next: Vec<Entry>,
}

/// Whose a queue is: the server's, or a Jellyfin app's own (read only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldBy {
    Server,
    App,
}

/// A session's queue, as it's shown to its profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueView {
    pub session: Uuid,
    /// Goes up with each change.
    pub version: u64,
    pub kind: QueueKind,
    pub now: Option<Entry>,
    /// Up next, in order.
    pub next: Vec<Entry>,
    pub source: Option<SourceView>,
    pub held_by: HeldBy,
    /// The session's profile's.
    pub autoplay: bool,
}

/// A queue in a few words, for a remote's bar: how many are in Up next,
/// and the first of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueSummary {
    pub session: Uuid,
    pub version: u64,
    pub count: usize,
    pub first: Option<Entry>,
}

/// What plays next, as a report's answer names it near the end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsNext {
    pub entry: Entry,
    /// From the source, rather than Up next.
    pub from_source: bool,
    /// The player counts down [`AUTOPLAY_COUNT_S`] and plays it.
    pub autoplay: bool,
    /// It waits for a press: three titles played on their own in a row.
    pub still_watching: bool,
}

/// Where an add puts its titles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// At the front of Up next, in the order given (Play next).
    Next,
    /// At its end (Add to queue).
    Last,
    /// At its end, to follow a list's first title: in place of the source
    /// and of what the list before put in, as many as there's room for.
    Then,
}

/// Titles taken out of a queue, for [`Playback::queue_put_back`].
#[derive(Debug, Clone, Default)]
pub struct TakenOut {
    /// The places, among those put back, of the ones that were a list's
    /// ([`Entry::from_list`]).
    pub from_list: HashSet<usize>,
    /// The queue's version they were taken out of; `None` where it isn't
    /// known, and a list's are put back whatever was played since.
    pub version: Option<u64>,
}

/// Who changes a queue, as the caller worked it out: the session's own
/// profile, or an administrator, who may only remove and clear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changer {
    /// The session's own profile, from a device of this name.
    Own { device: String },
    /// An administrator stepping in, as profile `profile`.
    Admin { profile: Uuid },
}

/// Why a queue wasn't shown or changed.
#[derive(Debug, thiserror::Error)]
pub enum QueueError {
    /// No such session, entry or title, or not one the profile sees.
    #[error("there's no such session, entry or title")]
    NotFound,
    /// The session ended.
    #[error("the session ended")]
    Gone,
    /// An administrator may only remove entries and clear the queue.
    #[error("an administrator may only remove entries and clear the queue")]
    NotAllowed,
    /// A Jellyfin app's own queue, which the server can't change.
    #[error("the queue is a Jellyfin app's own")]
    HeldByApp,
    /// A title that's never queued: an extra, a trailer, a book, a channel,
    /// an episode still to air.
    #[error("that title can't be queued")]
    NotQueueable,
    /// A track into a queue of films and episodes, or the other way round.
    #[error("the queue holds the other kind")]
    Kind,
    /// The queue is at its limit.
    #[error("the queue is full")]
    Full,
    /// A move after an entry that's gone, or a list's titles put back once
    /// another list has taken their place: the queue as it is, to show again.
    #[error("the queue changed")]
    Conflict(Box<QueueView>),
    /// More changes than a profile may make.
    #[error("too many changes")]
    TooMany,
    /// The profile's limits can't be read now, so what it sees can't be
    /// told.
    #[error("the profile's limits can't be read: {0}")]
    LimitsUnreadable(String),
    #[error(transparent)]
    Catalog(#[from] catalog::CatalogError),
}

/// A session's queue as kept.
#[derive(Debug, Clone)]
pub(crate) struct Queue {
    /// Its own, for as long as it's kept: it stays as the queue goes from
    /// session to session.
    key: u64,
    profile: Uuid,
    device: Uuid,
    /// The live session holding it; `None` once it ended, while it's kept
    /// for the device.
    session: Option<Uuid>,
    /// The sessions that held it before, the last last
    /// ([`HELD_BEFORE_AT_MOST`]): a change sent to one just as another took
    /// over is made here, and once its session ended, one that names the
    /// last (a cast's next try, a move) takes it still.
    before: Vec<Uuid>,
    /// When its session ended.
    left: Option<Duration>,
    /// Picking it up says nothing: it was made for the device's next
    /// session (a Jellyfin app's Play next to an idle player).
    quiet: bool,
    version: u64,
    /// The version the last list played made: an entry of a list, taken out
    /// of an earlier one, was of a list before it.
    listed: u64,
    kind: QueueKind,
    held_by: HeldBy,
    now: Option<Entry>,
    next: Vec<Entry>,
    source: Option<Source>,
    /// The profile's access as its session started: the limits, read
    /// again where they can be.
    access: Access,
    /// The other profiles of a watching-together group it's the queue of:
    /// a title is added only if every one of them sees it too.
    group: Vec<Uuid>,
    /// Titles autoplayed in a row with nothing touched.
    run: u32,
    /// Works the profile no longer sees, as last checked: left out of what's
    /// shown and skipped.
    hidden: Vec<Uuid>,
    /// What plays now is an extra or a trailer, after which nothing plays
    /// on its own: Up next waits for the next title played.
    after_extra: bool,
    /// What the extra or trailer it plays interrupted: played again from
    /// anywhere, it carries on the source.
    interrupted: Option<Uuid>,
    /// Kept for a device, the change that last put something in it: an
    /// undo puts back what was before only if it's still its own.
    stamp: u64,
}

#[derive(Debug, Clone)]
struct Source {
    kind: SourceKind,
    id: Uuid,
    title: String,
    /// The last of its titles played, and where in it where that's known
    /// (a title can be in a playlist twice): the source carries on after
    /// it.
    last: Option<(Uuid, Option<usize>)>,
    /// When `last` began to play, in milliseconds since 1970: an episode
    /// watched before then is being seen again, before its play has a
    /// place kept.
    last_since: i64,
    /// Its next titles as last worked out, with their entries' ids, so a
    /// play of one names it, and where each is in it.
    shown: Vec<Entry>,
    shown_at: Vec<usize>,
}

impl Queue {
    fn changed(&mut self) {
        self.version += 1;
    }

    /// Its session no longer holds it: it's among those that did.
    fn let_go(&mut self) {
        self.before.extend(self.session.take());
        let gone = self.before.len().saturating_sub(HELD_BEFORE_AT_MOST);
        self.before.drain(..gone);
    }

    /// Changed by a list played ([`Queue::listed`]).
    fn list_played(&mut self) {
        self.changed();
        self.listed = self.version;
    }

    /// Takes back a title its device went on to while a session waited for
    /// it, as had it been taken then: that one is next again, if it came
    /// from Up next. What was put in or taken out of Up next stays so.
    fn back_to(&mut self, was: Waited) {
        let work = |now: &Option<Entry>| now.as_ref().map(|now| now.work);
        if work(&self.now) == work(&was.now) {
            return;
        }
        if let Some(gone_on_to) = self.now.take().filter(|now| was.next.contains(&now.id)) {
            self.next.insert(0, gone_on_to);
        }
        self.now = was.now;
        self.source = was.source;
    }

    fn visible<'a>(&'a self, entries: &'a [Entry]) -> impl Iterator<Item = &'a Entry> {
        entries.iter().filter(|e| !self.hidden.contains(&e.work))
    }

    fn summary(&self, session: Uuid) -> QueueSummary {
        QueueSummary {
            session,
            version: self.version,
            count: self.visible(&self.next).count(),
            first: self.visible(&self.next).next().cloned(),
        }
    }

    /// Puts `entries` in Up next, `at` the front or its end; as a list's, in
    /// place of the source and the list before ([`At::Then`]); or (with
    /// `None`) in place of all of Up next and the source (Play shuffled).
    /// Nothing to add changes nothing, but for a list with nothing after its
    /// first title, which still takes the place of the one before.
    fn put(&mut self, mut entries: Vec<Entry>, at: Option<At>) -> Result<Option<Change>, QueueError> {
        if entries.iter().any(|e| e.queue_kind() != self.kind) {
            return Err(QueueError::Kind);
        }
        let at = match at {
            Some(At::Next) => 0,
            Some(At::Last) => self.next.len(),
            Some(At::Then) => {
                let by_hand: Vec<Entry> = self.next.iter().filter(|e| !e.from_list).cloned().collect();
                entries.truncate(QUEUE_AT_MOST.saturating_sub(by_hand.len()));
                // One kept for the device takes a list's titles of the other
                // kind, and still carries on what it was played from.
                let carries_on = self.source.clone().filter(|_| self.session.is_none());
                let change = self.put_list(by_hand, entries);
                self.source = carries_on;
                return Ok(Some(change));
            }
            None if entries.len() > QUEUE_AT_MOST => return Err(QueueError::Full),
            None => return Ok(Some(self.put_list(Vec::new(), entries))),
        };
        if self.next.len() + entries.len() > QUEUE_AT_MOST {
            return Err(QueueError::Full);
        }
        if entries.is_empty() {
            return Ok(None);
        }
        let added = entries.iter().map(|e| e.id).collect();
        self.next.splice(at..at, entries);
        self.changed();
        Ok(Some(Change { key: self.key, added, replaced: None, kept: None }))
    }

    /// Makes Up next what `stays` of it, then `entries`, a list's, which
    /// take the place of the rest and of the source.
    fn put_list(&mut self, stays: Vec<Entry>, entries: Vec<Entry>) -> Change {
        let added = entries.iter().map(|e| e.id).collect();
        let listed = entries.into_iter().map(|e| Entry { from_list: true, ..e });
        let next = std::mem::replace(&mut self.next, stays.into_iter().chain(listed).collect());
        let (source, listed) = (self.source.take(), self.listed);
        self.list_played();
        let replaced = Some(Replaced { next, source, listed, version: self.version });
        Change { key: self.key, added, replaced, kept: None }
    }
}

/// What a change put in a queue, for [`Playback::queue_undo`] to take out
/// again when what it was made for can't be done (a Jellyfin command whose
/// Play can't be sent), or [`Playback::queue_unanswered`] to leave in, said,
/// when it may have been.
#[derive(Debug, Default)]
#[must_use]
pub struct QueueUndo(Vec<Change>);

/// What a change put in one queue.
#[derive(Debug)]
struct Change {
    /// The queue's.
    key: u64,
    /// The entries it added.
    added: Vec<Uuid>,
    /// A list's: what it replaced.
    replaced: Option<Replaced>,
    /// A queue kept for a device: whether it was quiet, and when it was
    /// left, before; and this change's stamp, so only its own is put back.
    kept: Option<(bool, Option<Duration>, u64)>,
}

#[derive(Debug)]
struct Replaced {
    next: Vec<Entry>,
    source: Option<Source>,
    listed: u64,
    /// The queue's version once replaced: put back only if nothing changed
    /// it since.
    version: u64,
}

/// What a session starting takes over, worked out as it's registered.
pub(crate) struct Takeover {
    pub session: Uuid,
    pub profile: Uuid,
    pub device: Uuid,
    pub kind: QueueKind,
    pub work: Uuid,
    pub entry_kind: EntryKind,
    pub title: String,
    pub duration_ms: Option<i64>,
    pub access: Access,
    /// The entry it plays, when it plays one of the queue's.
    pub entry: Option<Uuid>,
    /// What it was started from, with the source's title: `None` keeps the
    /// queue's when it plays an entry, else leaves it with none.
    pub from: Option<(SourceRef, String)>,
    /// It was started on its own, by autoplay.
    pub autoplayed: bool,
    /// A Jellyfin app plays it, which keeps its own queue.
    pub app: bool,
    /// It's an extra or a trailer: nothing plays after it on its own.
    pub extra: bool,
    /// When it began, in milliseconds since 1970.
    pub at_ms: i64,
    /// It plays its title anew from the start (Play again), rather than
    /// carrying a play on (a track change) or picking one up part way (a
    /// move to a cast).
    pub anew: bool,
    /// The sessions whose queue it may take, the first first: the one
    /// whose queue was moved to it, the one it replaces, the device's own.
    pub from_sessions: Vec<Uuid>,
    /// The queue it waited for ([`Queues::take_over_once_it_plays`]).
    pub waited_for: Option<Waited>,
}

/// A queue as it was when a session began to wait for it.
pub(crate) struct Waited {
    key: u64,
    /// The device it was on: it may be taken from a later session of that
    /// one too, and from no other's.
    device: Uuid,
    now: Option<Entry>,
    /// Up next's entries.
    next: Vec<Uuid>,
    source: Option<Source>,
}

impl Takeover {
    /// Whether it may take `queue`: the profile's, of the kind it plays, and
    /// the server's unless an app plays it.
    fn may_take(&self, queue: &Queue) -> bool {
        queue.profile == self.profile && queue.kind == self.kind && (queue.held_by == HeldBy::Server || self.app)
    }
}

/// The queues, kept with the sessions' state.
#[derive(Default)]
pub(crate) struct Queues {
    all: Vec<Queue>,
    /// The last queue's key given.
    keys: u64,
    /// Each profile's changes in the last second.
    changes: HashMap<Uuid, VecDeque<Duration>>,
    /// Sessions that take a queue over only once they play
    /// ([`Queued::once_plays`]), each with when it started.
    waiting: Vec<(Takeover, Duration)>,
}

impl Queues {
    fn of(&self, session: Uuid) -> Option<&Queue> {
        self.all.iter().find(|q| q.session == Some(session))
    }

    fn of_mut(&mut self, session: Uuid) -> Option<&mut Queue> {
        self.all.iter_mut().find(|q| q.session == Some(session))
    }

    /// Where the queue `session` holds, or held until another took it over
    /// (another quality, a move, the next title), is.
    fn held_at(&self, session: Uuid) -> Option<usize> {
        let held = |q: &Queue| q.session.is_some() && q.before.contains(&session);
        self.all.iter().position(|q| q.session == Some(session)).or_else(|| self.all.iter().position(held))
    }

    fn held(&self, session: Uuid) -> Option<&Queue> {
        self.held_at(session).map(|at| &self.all[at])
    }

    fn held_mut(&mut self, session: Uuid) -> Option<&mut Queue> {
        self.held_at(session).map(|at| &mut self.all[at])
    }

    fn new_key(&mut self) -> u64 {
        self.keys += 1;
        self.keys
    }

    /// Puts `entries` (as [`Queue::put`] does) in the queue the device
    /// `device` takes up next for `profile`, kept for it: the one of `kind`
    /// it left, as [`Queues::take_over`] finds it, else a new one. Once
    /// given something, its next session picks it up without saying so,
    /// unless what it was for went unanswered
    /// ([`Playback::queue_unanswered`]).
    #[allow(clippy::too_many_arguments)]
    fn put_for_device(
        &mut self,
        profile: Uuid,
        device: Uuid,
        kind: QueueKind,
        access: Access,
        now: Duration,
        entries: Vec<Entry>,
        at: Option<At>,
    ) -> Result<Option<Change>, QueueError> {
        let found = self.all.iter().position(|q| {
            q.session.is_none()
                && q.profile == profile
                && q.device == device
                && q.kind == kind
                && q.held_by == HeldBy::Server
                && q.left.is_some_and(|left| now.saturating_sub(left) < KEPT_FOR)
        });
        let at_ = match found {
            Some(at_) => at_,
            None => {
                let key = self.new_key();
                self.all.push(Queue {
                    key,
                    profile,
                    device,
                    session: None,
                    before: Vec::new(),
                    left: Some(now),
                    quiet: true,
                    version: 0,
                    listed: 0,
                    kind,
                    held_by: HeldBy::Server,
                    now: None,
                    next: Vec::new(),
                    source: None,
                    access,
                    group: Vec::new(),
                    run: 0,
                    hidden: Vec::new(),
                    after_extra: false,
                    interrupted: None,
                    stamp: 0,
                });
                self.all.len() - 1
            }
        };
        let stamp = self.new_key();
        let queue = &mut self.all[at_];
        let was = (queue.quiet, queue.left);
        let mut change = queue.put(entries, at)?;
        if let Some(change) = &mut change {
            // Made for the device's next session, which picks it up with
            // what it's sent to play: nothing to say.
            queue.quiet = true;
            queue.left = Some(now);
            queue.stamp = stamp;
            change.kept = Some((was.0, was.1, stamp));
        }
        Ok(change)
    }

    /// Puts `entries` (as [`Queue::put`] does) in the queue of their kind:
    /// `session`'s when it's of that kind, else the one the device `device`
    /// takes up next. Those of `kind`, what's played with them, first (with
    /// none of them, `kind`'s queue is still replaced); all or none.
    #[allow(clippy::too_many_arguments)]
    fn put_by_kind(
        &mut self,
        profile: Uuid,
        session: Option<Uuid>,
        device: Uuid,
        access: &Access,
        now: Duration,
        kind: QueueKind,
        entries: Vec<Entry>,
        at: Option<At>,
    ) -> Result<QueueUndo, QueueError> {
        let (own, other): (Vec<Entry>, Vec<Entry>) = entries.into_iter().partition(|e| e.queue_kind() == kind);
        let other = other.first().map(Entry::queue_kind).map(|kind| (kind, other));
        let mut undo = QueueUndo::default();
        for (kind, entries) in std::iter::once((kind, own)).chain(other) {
            let live = session.and_then(|s| self.of_mut(s)).filter(|q| q.kind == kind);
            let put = match live {
                Some(queue) => queue.put(entries, at),
                None => self.put_for_device(profile, device, kind, access.clone(), now, entries, at),
            };
            match put {
                Ok(change) => undo.0.extend(change),
                Err(err) => {
                    self.undo(undo);
                    return Err(err);
                }
            }
        }
        Ok(undo)
    }

    /// Takes out again what a change put in ([`Playback::queue_undo`]): the
    /// sessions whose queue changed.
    fn undo(&mut self, undo: QueueUndo) -> Vec<Uuid> {
        undo.0.into_iter().filter_map(|change| self.take_back(change)).collect()
    }

    fn take_back(&mut self, change: Change) -> Option<Uuid> {
        let queue = self.all.iter_mut().find(|q| q.key == change.key)?;
        let changed = match change.replaced {
            Some(replaced) if replaced.version == queue.version => {
                queue.next = replaced.next;
                queue.source = replaced.source;
                queue.listed = replaced.listed;
                true
            }
            _ => {
                let before = queue.next.len();
                queue.next.retain(|e| !change.added.contains(&e.id));
                queue.next.len() != before
            }
        };
        // Unless something since left it again (another add, a session that
        // took it up and ended).
        if let Some((quiet, left, set)) = change.kept
            && queue.session.is_none()
            && queue.stamp == set
        {
            queue.quiet = quiet;
            queue.left = left;
            queue.stamp = 0;
        }
        if !changed {
            return None;
        }
        queue.changed();
        queue.session
    }

    /// Where the queue `takeover` names is: the first of its
    /// `from_sessions` with one it may take.
    fn named(&self, takeover: &Takeover, now: Duration) -> Option<usize> {
        takeover.from_sessions.iter().find_map(|s| {
            self.all.iter().position(|q| {
                let kept = q.left.is_some_and(|left| now.saturating_sub(left) < KEPT_FOR);
                let held = q.session == Some(*s) || (q.session.is_none() && q.before.last() == Some(s) && kept);
                held && takeover.may_take(q)
            })
        })
    }

    /// A new session takes over a queue: the first of `from_sessions` with
    /// one, else the one its device left for the profile within
    /// [`KEPT_FOR`], else a new one. One of the other kind is left (a track
    /// played starts a new queue). How many were in Up next when it was
    /// picked up from earlier, to say so once.
    pub(crate) fn take_over(
        &mut self,
        mut takeover: Takeover,
        now: Duration,
        new_id: impl Fn() -> Uuid,
    ) -> Option<usize> {
        // One it may not take (a track's queue for a film) is passed over
        // for the next, and the device's own.
        let usable = |q: &Queue| takeover.may_take(q);
        let kept = |q: &Queue| q.left.is_some_and(|left| now.saturating_sub(left) < KEPT_FOR);
        let waited_for = takeover.waited_for.as_ref().and_then(|was| {
            self.all.iter().position(|q| {
                q.key == was.key && q.device == was.device && (q.session.is_some() || kept(q)) && usable(q)
            })
        });
        let found = waited_for.or_else(|| self.named(&takeover, now)).map(|at| (at, false)).or_else(|| {
            self.all
                .iter()
                .position(|q| q.session.is_none() && q.device == takeover.device && kept(q) && usable(q))
                .map(|at| (at, true))
        });
        let (mut queue, picked_up) = match found {
            Some((at, picked_up)) => (self.all.swap_remove(at), picked_up),
            None => (
                Queue {
                    key: self.new_key(),
                    profile: takeover.profile,
                    device: takeover.device,
                    session: None,
                    before: Vec::new(),
                    left: None,
                    quiet: false,
                    version: 0,
                    listed: 0,
                    kind: takeover.kind,
                    held_by: if takeover.app { HeldBy::App } else { HeldBy::Server },
                    now: None,
                    next: Vec::new(),
                    source: None,
                    access: takeover.access.clone(),
                    group: Vec::new(),
                    run: 0,
                    hidden: Vec::new(),
                    after_extra: false,
                    interrupted: None,
                    stamp: 0,
                },
                false,
            ),
        };
        queue.let_go();
        if let Some(was) = takeover.waited_for.take_if(|was| was.key == queue.key) {
            queue.back_to(was);
        }
        // Another list played takes the place of what the one before put in.
        let list = takeover.entry.is_none() && takeover.from.as_ref().is_some_and(|(from, _)| from.kind.is_list());
        if list {
            queue.next.retain(|e| !e.from_list);
            queue.list_played();
        }
        let said = Some(queue.visible(&queue.next).count()).filter(|n| picked_up && !queue.quiet && *n > 0);
        // The same title again (a step of Automatic, a track or quality
        // change, a move to a cast, a reload) keeps its source. Autoplay's
        // run goes on only through a hand-over: a queue picked up from
        // earlier, or one left a while before it was named, starts again.
        let again = queue.now.as_ref().is_some_and(|now| now.work == takeover.work);
        let handed_over = !picked_up && queue.left.is_none_or(|left| now.saturating_sub(left) <= HANDED_OVER_WITHIN);
        let run = if handed_over { queue.run } else { 0 };
        queue.session = Some(takeover.session);
        queue.device = takeover.device;
        queue.left = None;
        queue.quiet = false;
        let back = queue.interrupted == Some(takeover.work);
        queue.interrupted = match (takeover.extra, queue.after_extra) {
            (true, true) => queue.interrupted,
            (true, false) => queue.now.as_ref().map(|now| now.work),
            (false, _) => None,
        };
        queue.after_extra = takeover.extra;
        queue.access = takeover.access;
        queue.run = match (takeover.autoplayed, again && handed_over) {
            (true, _) => run.saturating_add(1),
            (false, true) => run,
            (false, false) => 0,
        };
        // The entry it plays leaves Up next (the ones before it stay), or
        // is the source's next.
        let from_next = takeover.entry.and_then(|id| queue.next.iter().position(|e| e.id == id));
        let from_source = takeover.entry.and_then(|id| {
            let source = queue.source.as_ref()?;
            let at = source.shown.iter().position(|e| e.id == id)?;
            Some((source.shown[at].clone(), source.shown_at.get(at).copied()))
        });
        // A play of one of its entries knows the queue: nothing to say.
        let said = said.filter(|_| from_next.is_none() && from_source.is_none());
        let source_at = from_source.as_ref().map(|(_, at)| *at);
        // An entry named that's gone (the source worked out again
        // meanwhile): one of the source's titles still moves it on.
        let unmatched = takeover.entry.is_some() && from_next.is_none() && from_source.is_none();
        let mut playing = match (from_next, from_source) {
            (Some(at), _) => queue.next.remove(at),
            (None, Some((entry, _))) => entry,
            (None, None) => Entry {
                id: new_id(),
                work: takeover.work,
                kind: takeover.entry_kind,
                title: takeover.title.clone(),
                show: None,
                show_id: None,
                season: None,
                episode: None,
                last_episode: None,
                duration_ms: takeover.duration_ms,
                added_by: None,
                from_list: false,
            },
        };
        // The entry named may be of another work than what plays (a work
        // merged meanwhile): what plays is what it is.
        if playing.work != takeover.work {
            playing = Entry { work: takeover.work, title: takeover.title, ..playing };
        }
        // Played anew from somewhere (Play on another page) changes the
        // source, and a title played on its own leaves none, but an extra or
        // a trailer, which only interrupts it, and then the title it
        // interrupted; Up next stays.
        // The source moves on past one of its titles played, and not past
        // one of Up next's.
        match (takeover.entry, takeover.from) {
            (None, Some((from, title))) => {
                queue.source = Some(Source {
                    kind: from.kind,
                    id: from.id,
                    title,
                    last: Some((takeover.work, from.at)),
                    last_since: takeover.at_ms,
                    shown: Vec::new(),
                    shown_at: Vec::new(),
                });
            }
            (None, None) if !again && !back && !takeover.extra => queue.source = None,
            _ => {}
        }
        if let (Some(source), Some(at)) = (queue.source.as_mut(), source_at) {
            source.last = Some((takeover.work, at));
            source.last_since = takeover.at_ms;
        }
        // An episode of the source's show played from Up next moves the
        // show on past it (playback.md#the-queue).
        if let Some(source) = queue.source.as_mut().filter(|s| s.kind == SourceKind::Show)
            && from_next.is_some()
            && playing.show_id == Some(source.id)
        {
            source.last = Some((takeover.work, None));
            source.last_since = takeover.at_ms;
        }
        if let Some(source) = queue.source.as_mut().filter(|_| unmatched)
            && let Some(at) = source.shown.iter().position(|e| e.work == takeover.work)
        {
            source.last = Some((takeover.work, source.shown_at.get(at).copied()));
            source.last_since = takeover.at_ms;
        }
        if let Some(source) = queue.source.as_mut() {
            // The same title played anew from its start (Play again) began
            // again; one carried on or picked up began when it first did.
            if again && takeover.anew && source.last.is_some_and(|(work, _)| work == takeover.work) {
                source.last_since = takeover.at_ms;
            }
            source.shown.clear();
            source.shown_at.clear();
        }
        queue.now = Some(playing);
        queue.changed();
        self.all.push(queue);
        said
    }

    /// A new session takes its queue over once it plays ([`Queues::plays`]):
    /// until then, and should it never play, the queue stays where it is.
    /// One it names goes with it though the device it's on plays its next
    /// title, or in another quality, by then.
    pub(crate) fn take_over_once_it_plays(&mut self, mut takeover: Takeover, now: Duration) {
        takeover.waited_for = self.named(&takeover, now).map(|at| {
            let queue = &self.all[at];
            Waited {
                key: queue.key,
                device: queue.device,
                now: queue.now.clone(),
                next: queue.next.iter().map(|e| e.id).collect(),
                source: queue.source.clone(),
            }
        });
        self.waiting.push((takeover, now));
    }

    /// `session` plays: it takes over the queue it waited with, as of when
    /// it started. Whether it waited with one.
    fn plays(&mut self, session: Uuid, new_id: impl Fn() -> Uuid) -> bool {
        let Some(at) = self.waiting.iter().position(|(takeover, _)| takeover.session == session) else { return false };
        let (takeover, started) = self.waiting.swap_remove(at);
        self.take_over(takeover, started, new_id);
        true
    }

    /// `session` ended: its queue stays with its device for the profile,
    /// unless another session took it. One it was yet to take stays where
    /// it is.
    pub(crate) fn left(&mut self, session: Uuid, now: Duration) {
        self.waiting.retain(|(takeover, _)| takeover.session != session);
        if let Some(queue) = self.of_mut(session) {
            queue.let_go();
            queue.left = Some(now);
            queue.stamp = 0;
        }
    }

    /// Someone touched `session`: autoplay's run starts again.
    pub(crate) fn touched(&mut self, session: Uuid) {
        if let Some(queue) = self.of_mut(session) {
            queue.run = 0;
        }
    }

    /// Forgets queues left [`KEPT_FOR`] ago, and those left with nothing in
    /// them.
    pub(crate) fn forget(&mut self, now: Duration) {
        self.all.retain(|q| match q.left {
            None => q.session.is_some(),
            Some(left) => {
                now.saturating_sub(left) < KEPT_FOR
                    && (!q.next.is_empty() || q.source.is_some())
                    && q.held_by == HeldBy::Server
            }
        });
        self.changes.retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < Duration::from_secs(1)));
    }

    /// Counts a change by `profile`: [`CHANGES_A_SECOND`] at most.
    fn count_change(&mut self, profile: Uuid, now: Duration) -> Result<(), QueueError> {
        let second = Duration::from_secs(1);
        if self.changes.len() >= COUNTED_AT_MOST && !self.changes.contains_key(&profile) {
            self.changes.retain(|_, times| times.back().is_some_and(|t| now.saturating_sub(*t) < second));
            if self.changes.len() >= COUNTED_AT_MOST {
                return Err(QueueError::TooMany);
            }
        }
        let times = self.changes.entry(profile).or_default();
        while times.front().is_some_and(|t| now.saturating_sub(*t) >= second) {
            times.pop_front();
        }
        if times.len() >= CHANGES_A_SECOND {
            return Err(QueueError::TooMany);
        }
        times.push_back(now);
        Ok(())
    }

    /// The queue of `session`, wherever it is by now ([`Queues::held_at`]),
    /// if `changer` may change it this way: `own`, a change only its own
    /// profile makes.
    fn changeable(&mut self, session: Uuid, changer: &Changer, own: bool) -> Result<&mut Queue, QueueError> {
        let queue = self.held_mut(session).ok_or(QueueError::NotFound)?;
        if own && matches!(changer, Changer::Admin { .. }) {
            return Err(QueueError::NotAllowed);
        }
        if queue.held_by == HeldBy::App {
            return Err(QueueError::HeldByApp);
        }
        Ok(queue)
    }
}

/// What playing reads of a session's queue to start: the request's queue
/// fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Queued {
    /// The entry it plays, with `replaces`.
    pub entry: Option<Uuid>,
    /// What it was started from.
    pub from: Option<SourceRef>,
    /// The player started it on its own, at the end of the one before.
    pub autoplayed: bool,
    /// The session whose queue goes with it: playback moved here from
    /// another device (a browser's to a cast device).
    pub queue_from: Option<Uuid>,
    /// It takes its queue only once [`Playback::queue_taken`] says it plays:
    /// a cast's try, which may never play while the session whose queue it
    /// is plays on. It has none until then.
    pub once_plays: bool,
    /// A Jellyfin app plays it, which keeps its own queue: the server's
    /// shows what it reports, read only.
    pub app: bool,
}

/// Whether a profile autoplays, as the accounts part keeps it
/// (`playing.autoplay`): the API gives it as it's given playback.
pub trait Autoplay: Send + Sync + 'static {
    /// `profile`'s choice; an error when it can't be read, taken as on.
    fn autoplay<'a>(
        &'a self,
        profile: Uuid,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool, String>> + Send + 'a>>;
}

/// Told of each change to a queue, by its session, to send the targets'
/// state again.
pub type QueueListener = std::sync::Arc<dyn Fn(Uuid) + Send + Sync>;

/// Today, as the catalog writes dates: `YYYY-MM-DD`, in UTC.
fn today(context: &context::Context) -> String {
    context::time::date(context.now_ms().div_euclid(86_400_000))
}

/// Whether a title of `title`'s may be queued: a film or an episode that
/// has aired, with a copy to play; or a track.
fn queueable(title: &QueueTitle, today: &str) -> bool {
    if title.extra_type.is_some() || !title.has_copy {
        return false;
    }
    match title.kind.as_str() {
        "movie" | "track" => true,
        // Aired: a date to the day that's past, or none known.
        "episode" => title.date.as_deref().and_then(|d| d.get(..10)).is_none_or(|day| day <= today),
        _ => false,
    }
}

impl Playback {
    /// Whether `title` may go in a queue now: not an extra, with a copy,
    /// and aired, as a list's titles are taken for a source.
    pub fn queueable_now(&self, title: &QueueTitle) -> bool {
        queueable(title, &today(self.inner_context()))
    }

    fn queues(&self) -> std::sync::MutexGuard<'_, crate::sessions::State> {
        self.state_lock()
    }

    /// Tells the listener the queue `session` holds, or held, changed.
    fn queue_changed(&self, session: Uuid) {
        let holder = self.queues().queues.held(session).and_then(|q| q.session);
        if let Some(listener) = self.inner_queue_listener() {
            listener(holder.unwrap_or(session));
        }
    }

    /// `session`, started with [`Queued::once_plays`], plays: it takes its
    /// queue over, as that is by now.
    pub fn queue_taken(&self, session: Uuid) {
        let context = self.inner_context();
        if self.queues().queues.plays(session, || context.new_id()) {
            self.queue_changed(session);
        }
    }

    /// The profile of the live session `session`, or of the one that took
    /// its queue over since, whose queue it is: the caller decides from it
    /// who may change the queue.
    pub fn queue_owner(&self, session: Uuid) -> Option<Uuid> {
        self.queues().queues.held(session).map(|q| q.profile)
    }

    /// The live session the device `device` plays for `profile`, whose
    /// queue its target shows.
    pub fn live_session(&self, profile: Uuid, device: Uuid) -> Option<Uuid> {
        self.live_session_of(profile, device)
    }

    /// `session`'s queue as a Jellyfin session lists it (`NowPlayingQueue`):
    /// the entry playing, then Up next and the source's next one, each as
    /// its entry's id and its work; titles the profile no longer sees left
    /// out.
    pub fn queue_items(&self, session: Uuid) -> (Option<Uuid>, Vec<(Uuid, Uuid)>) {
        let state = self.queues();
        let Some(queue) = state.queues.of(session) else { return (None, Vec::new()) };
        let source = queue.source.iter().flat_map(|s| queue.visible(&s.shown)).take(1);
        let items = queue.now.iter().chain(queue.visible(&queue.next)).chain(source).map(|e| (e.id, e.work)).collect();
        (queue.now.as_ref().map(|e| e.id), items)
    }

    /// A summary of `session`'s queue, for a remote's bar; `None` for a
    /// session with no queue the server holds.
    pub fn queue_summary(&self, session: Uuid) -> Option<QueueSummary> {
        let state = self.queues();
        let queue = state.queues.of(session).filter(|q| q.held_by == HeldBy::Server)?;
        Some(queue.summary(session))
    }

    /// The access a queue's titles are checked against: its profile's
    /// limits now, where they're read again, else as its session started.
    async fn queue_access(&self, profile: Uuid, kept: Access) -> Result<Access, QueueError> {
        match self.limits_now_of(profile).await {
            Ok(Some(access)) => Ok(access),
            Ok(None) if self.limits_are_read() => Ok(Access::everything()),
            Ok(None) => Ok(kept),
            Err(LimitsUnread(err)) => Err(QueueError::LimitsUnreadable(err)),
        }
    }

    /// Whether `profile` autoplays: on where it can't be read.
    async fn autoplays(&self, profile: Uuid) -> bool {
        let Some(autoplay) = self.autoplay_reader() else { return true };
        autoplay.autoplay(profile).await.unwrap_or_else(|err| {
            tracing::warn!(%profile, "a profile's autoplay can't be read: {err}");
            true
        })
    }

    /// `session`'s queue as its profile sees it now: entries it no longer
    /// sees left out, the rest as the catalog names them, and the source's
    /// next three.
    pub async fn queue(&self, session: Uuid) -> Result<QueueView, QueueError> {
        if self.queues().queues.of(session).is_none() {
            return Err(QueueError::NotFound);
        }
        self.queue_held(session).await
    }

    /// The queue `session` holds, or held until another session took it
    /// over, as [`Playback::queue`] gives it: what a change made to it
    /// answers.
    pub async fn queue_held(&self, session: Uuid) -> Result<QueueView, QueueError> {
        let (profile, access, works, source) = {
            let state = self.queues();
            let queue = state.queues.held(session).ok_or(QueueError::NotFound)?;
            let works: Vec<Uuid> = queue.now.iter().chain(&queue.next).map(|e| e.work).collect();
            let source = queue.source.as_ref().map(|s| (s.kind, s.id, s.last, s.last_since));
            (queue.profile, queue.access.clone(), works, source)
        };
        let access = self.queue_access(profile, access).await?;
        let titles = self.inner_catalog().queue_titles(&access, &works).await?;
        let next_of_source = match source {
            Some((kind, id, last, since)) => {
                // Up next's titles are skipped, and the one playing unless
                // it's the source's own at a known place (a title in a
                // playlist twice).
                let placed = matches!(last, Some((work, Some(_))) if works.first() == Some(&work));
                let skipped = if placed { &works[1..] } else { &works[..] };
                self.source_next(profile, &access, kind, id, last, since, skipped).await?
            }
            None => Vec::new(),
        };
        let autoplay = self.autoplays(profile).await;
        let mut state = self.queues();
        let queue = state.queues.held_mut(session).ok_or(QueueError::NotFound)?;
        let seen: HashMap<Uuid, &QueueTitle> = titles.iter().map(|t| (t.id, t)).collect();
        // What it sees now: those it no longer sees are hidden from here,
        // and those it sees again shown.
        queue.hidden = unseen(&works, |w| seen.contains_key(w));
        for entry in queue.now.iter_mut().chain(queue.next.iter_mut()) {
            if let Some(title) = seen.get(&entry.work) {
                entry.refreshed(title);
            }
        }
        if let Some(source) = queue.source.as_mut() {
            let kept = std::mem::take(&mut source.shown);
            let kept_at = std::mem::take(&mut source.shown_at);
            for (at, title) in &next_of_source {
                let was = kept.iter().zip(&kept_at).find(|(e, a)| e.work == title.id && *a == at);
                let id = was.map_or_else(|| self.new_id(), |(e, _)| e.id);
                source.shown.push(Entry::of(id, title, None));
                source.shown_at.push(*at);
            }
        }
        Ok(view(queue.session.unwrap_or(session), queue, autoplay))
    }

    /// The source's next titles after `last` (which began to play at
    /// `since`), as `access` sees them: those already in the queue
    /// skipped, [`SOURCE_SHOWN`] at most.
    #[allow(clippy::too_many_arguments)]
    async fn source_next(
        &self,
        profile: Uuid,
        access: &Access,
        kind: SourceKind,
        id: Uuid,
        last: Option<(Uuid, Option<usize>)>,
        since: i64,
        queued: &[Uuid],
    ) -> Result<Vec<(usize, QueueTitle)>, QueueError> {
        let items = match kind {
            SourceKind::Show => {
                return self.show_next(profile, access, id, last.map(|(work, _)| (work, since)), queued).await;
            }
            SourceKind::Playlist => self.inner_catalog().list_items(access, profile, ListKind::Playlist, id).await?,
            SourceKind::BoxSet => self.inner_catalog().list_items(access, profile, ListKind::BoxSet, id).await?,
            SourceKind::Collection => {
                self.inner_catalog().list_items(access, profile, ListKind::Collection, id).await?
            }
        };
        let Some(items) = items else { return Ok(Vec::new()) };
        // After where the last played is, else its first place in it. An
        // episode played for a whole show in it stands at the show's place,
        // whichever of its episodes stands there now (playback.md#the-queue).
        let show_of_last = match last {
            Some((work, at)) if at.is_none_or(|at| items.works.get(at) != Some(&work)) => {
                let titles = self.inner_catalog().queue_titles(access, &[work]).await?;
                titles.into_iter().find(|t| t.id == work).and_then(|t| t.show_id)
            }
            _ => None,
        };
        // Where it was played, as itself or for its whole show; else its
        // own place wherever it is now, else its show's.
        let own = |at: &usize, work: Uuid| items.works.get(*at) == Some(&work);
        let show = |at: &usize| show_of_last.is_some_and(|show| items.listed.get(*at) == Some(&show));
        let at = last.and_then(|(work, at)| {
            at.filter(|at| own(at, work))
                .or_else(|| at.filter(show))
                .or_else(|| (0..items.works.len()).find(|at| own(at, work)))
                .or_else(|| (0..items.works.len()).find(show))
        });
        let after = at.map_or(0, |at| at + 1);
        let candidates: Vec<(usize, Uuid)> =
            items.works.iter().copied().enumerate().skip(after).filter(|(_, w)| !queued.contains(w)).collect();
        let today = today(self.inner_context());
        let mut next = Vec::new();
        // In pages, as some may not be queueable (an extra in a
        // collection, a show with nothing left).
        for page in candidates.chunks(SOURCE_SHOWN * 4) {
            let works: Vec<Uuid> = page.iter().map(|(_, w)| *w).collect();
            let titles = self.inner_catalog().queue_titles(access, &works).await?;
            for (at, work) in page {
                if let Some(title) = titles.iter().find(|t| t.id == *work).filter(|t| queueable(t, &today)) {
                    next.push((*at, title.clone()));
                }
            }
            if next.len() >= SOURCE_SHOWN {
                break;
            }
        }
        next.truncate(SOURCE_SHOWN);
        Ok(next)
    }

    /// A show source's next episodes (catalog.md#next-up) after `last`, the
    /// last of its episodes played and when it began, as `access` sees
    /// them: from a special, the next special; from one being seen again,
    /// on in order; else its next unwatched. Worked out when it's reached, so an episode added by
    /// hand and played has moved it on; those in `queued` are passed over.
    /// From none of its episodes, the show's place, else its first.
    async fn show_next(
        &self,
        profile: Uuid,
        access: &Access,
        show: Uuid,
        last: Option<(Uuid, i64)>,
        queued: &[Uuid],
    ) -> Result<Vec<(usize, QueueTitle)>, QueueError> {
        let catalog = self.inner_catalog();
        let episodes = catalog.show_episodes(access, profile, show).await?;
        let from = last.and_then(|(work, since)| {
            let at = episodes.iter().position(|e| e.id == work)?;
            Some((at, seen_again(&episodes[at], since)))
        });
        let found = catalog::following(&episodes, from, SOURCE_SHOWN, |id| queued.contains(&id));
        let ids: Vec<Uuid> = found.iter().map(|at| episodes[*at].id).collect();
        let titles = catalog.queue_titles(access, &ids).await?;
        let today = today(self.inner_context());
        Ok(found
            .into_iter()
            .filter_map(|at| {
                let title = titles.iter().find(|t| t.id == episodes[at].id).filter(|t| queueable(t, &today))?;
                Some((at, title.clone()))
            })
            .collect())
    }

    /// The episodes a show or a season adds to a queue, as `access` sees
    /// them: a show, what its Play plays, or with `whole` (Play shuffled)
    /// all its episodes; a season, its episodes. Those with a copy here, in
    /// order (a double episode once). `None` for a work that's neither.
    async fn episodes_added(
        &self,
        profile: Uuid,
        access: &Access,
        title: &QueueTitle,
        whole: bool,
    ) -> Result<Option<Vec<Uuid>>, QueueError> {
        let catalog = self.inner_catalog();
        match title.kind.as_str() {
            "show" => {
                let episodes = catalog.show_episodes(access, profile, title.id).await?;
                if whole {
                    return Ok(Some(episodes.into_iter().filter(|e| e.playable()).map(|e| e.id).collect()));
                }
                Ok(Some(catalog::show_next(&episodes).map(|next| next.episode.id).into_iter().collect()))
            }
            "season" => {
                let Some(show) = catalog.show_of_season(title.id).await? else { return Ok(Some(Vec::new())) };
                let episodes = catalog.show_episodes(access, profile, show.0).await?;
                Ok(Some(episodes.into_iter().filter(|e| e.season == show.1 && e.playable()).map(|e| e.id).collect()))
            }
            _ => Ok(None),
        }
    }

    /// The titles `works` add, as `access` (and each of `group`'s) sees
    /// them, in order: a film or an episode itself; a show its next
    /// episode, a season its episodes; a playlist or a collection, its
    /// items (what isn't queued in it left out). A title it doesn't see
    /// answers [`QueueError::NotFound`], one never queued
    /// [`QueueError::NotQueueable`]; a show or a season with nothing to
    /// play is that alone, and passed over among others. [`ADD_AT_MOST`]
    /// at most.
    async fn titles_to_add(
        &self,
        profile: Uuid,
        access: &Access,
        group: &[Uuid],
        works: &[Uuid],
    ) -> Result<Vec<QueueTitle>, QueueError> {
        self.titles_of(profile, access, group, works, false).await
    }

    /// [`Playback::titles_to_add`]'s titles; or with `shuffled`, what Play
    /// shuffled plays of `works`, in a random order: a show is all its
    /// episodes, and of more titles than an add takes, any of them.
    async fn titles_of(
        &self,
        profile: Uuid,
        access: &Access,
        group: &[Uuid],
        works: &[Uuid],
        shuffled: bool,
    ) -> Result<Vec<QueueTitle>, QueueError> {
        let catalog = self.inner_catalog();
        let today = today(self.inner_context());
        let found = catalog.queue_titles(access, works).await?;
        let mut titles: Vec<QueueTitle> = Vec::new();
        for work in works {
            // Shuffled, each may give as many as an add takes, and those
            // that go in are picked from them all.
            let room = if shuffled { ADD_AT_MOST } else { ADD_AT_MOST - titles.len() };
            if room == 0 {
                break;
            }
            if let Some(title) = found.iter().find(|t| t.id == *work) {
                if let Some(mut episodes) = self.episodes_added(profile, access, title, shuffled).await? {
                    if shuffled {
                        shuffle(&mut episodes, self.inner_context());
                    }
                    let items = catalog.queue_titles(access, &episodes).await?;
                    let before = titles.len();
                    titles.extend(items.into_iter().filter(|t| queueable(t, &today)).take(room));
                    // Nothing to play in it: as a title never queued, alone;
                    // among others (a list's shows put in Up next), passed
                    // over.
                    if titles.len() == before && works.len() == 1 {
                        return Err(QueueError::NotQueueable);
                    }
                    continue;
                }
                if !queueable(title, &today) {
                    return Err(QueueError::NotQueueable);
                }
                titles.push(title.clone());
                continue;
            }
            let mut list = match catalog.list_items(access, profile, ListKind::Collection, *work).await? {
                Some(list) => list,
                None => match catalog.list_items(access, profile, ListKind::Playlist, *work).await? {
                    Some(list) => list,
                    None => catalog
                        .list_items(access, profile, ListKind::BoxSet, *work)
                        .await?
                        .ok_or(QueueError::NotFound)?,
                },
            };
            // In its order, a title in it twice added twice, a whole show
            // as its next episode.
            if shuffled {
                shuffle(&mut list.works, self.inner_context());
            }
            let items = catalog.queue_titles(access, &list.works).await?;
            let items: Vec<&QueueTitle> = items.iter().filter(|t| queueable(t, &today)).collect();
            titles.extend(
                list.works.iter().filter_map(|w| items.iter().find(|t| t.id == *w)).map(|t| (*t).clone()).take(room),
            );
        }
        if shuffled {
            shuffle(&mut titles, self.inner_context());
            titles.truncate(ADD_AT_MOST);
        }
        // A group's queue takes only what every profile in it sees.
        for other in group {
            let seen = self.queue_access(*other, Access::everything()).await?;
            let ids: Vec<Uuid> = titles.iter().map(|t| t.id).collect();
            let theirs = catalog.queue_titles(&seen, &ids).await?;
            if theirs.len() < titles.iter().map(|t| t.id).collect::<HashSet<_>>().len() {
                return Err(QueueError::NotFound);
            }
        }
        Ok(titles)
    }

    /// Adds `works` to `session`'s queue (Play next or Add to queue), by
    /// `changer`, the session's own profile: each checked against the
    /// session's profile, whoever adds it.
    pub async fn queue_add(
        &self,
        session: Uuid,
        changer: &Changer,
        works: &[Uuid],
        at: At,
    ) -> Result<QueueView, QueueError> {
        self.queue_put_back(session, changer, works, at, &TakenOut::default()).await
    }

    /// As [`Playback::queue_add`], of titles taken out before (Undo): a
    /// list's are the list's again, unless another list was played since,
    /// which would have taken their place too. With nothing else to put
    /// back, that answers [`QueueError::Conflict`] with the queue.
    pub async fn queue_put_back(
        &self,
        session: Uuid,
        changer: &Changer,
        works: &[Uuid],
        at: At,
        taken: &TakenOut,
    ) -> Result<QueueView, QueueError> {
        let (profile, access, group) = self.queue_change_start(session, changer, true)?;
        let access = self.queue_access(profile, access).await?;
        let titles = self.titles_to_add(profile, &access, &group, works).await?;
        let Changer::Own { device } = changer else { return Err(QueueError::NotAllowed) };
        let mut added = self.entries_of(&titles, profile, device);
        for (place, entry) in added.iter_mut().enumerate() {
            // A film or an episode, as an entry is, stands where it was named.
            entry.from_list = taken.from_list.contains(&place) && works.get(place) == Some(&entry.work);
        }
        let changed = {
            let mut state = self.queues();
            let queue = state.queues.changeable(session, changer, true)?;
            let late = taken.version.is_some_and(|version| version < queue.listed);
            if late && !added.is_empty() && added.iter().all(|e| e.from_list) {
                None
            } else {
                added.retain(|e| !(late && e.from_list));
                Some(queue.put(added, Some(at))?.is_some())
            }
        };
        match changed {
            Some(true) => self.queue_changed(session),
            Some(false) => {}
            None => return Err(QueueError::Conflict(Box::new(self.queue_held(session).await?))),
        }
        self.queue_held(session).await
    }

    /// The titles sent to follow one played (a list shuffled), as a queue
    /// of `profile`'s takes them within `access`: a whole show as its next
    /// episode, and what can't be queued left out, as nobody picked it by
    /// hand.
    async fn titles_then(
        &self,
        profile: Uuid,
        access: &Access,
        group: &[Uuid],
        works: &[Uuid],
    ) -> Result<Vec<QueueTitle>, QueueError> {
        let today = today(self.inner_context());
        let found = self.inner_catalog().queue_titles(access, works).await?;
        let holds = |work: &Uuid| {
            found
                .iter()
                .any(|t| t.id == *work && (matches!(t.kind.as_str(), "show" | "season") || queueable(t, &today)))
        };
        let works: Vec<Uuid> = works.iter().copied().filter(holds).collect();
        match self.titles_to_add(profile, access, group, &works).await {
            // A show alone, with nothing to play.
            Err(QueueError::NotQueueable) => Ok(Vec::new()),
            titles => titles,
        }
    }

    /// [`Playback::titles_then`]'s titles, for a player that keeps its own
    /// queue.
    pub async fn queue_titles(&self, profile: Uuid, access: Access, works: &[Uuid]) -> Result<Vec<Uuid>, QueueError> {
        Ok(self.titles_then(profile, &access, &[], works).await?.iter().map(|t| t.id).collect())
    }

    /// Puts `works`, sent to follow the title `session` plays, last in its
    /// queue, as [`Playback::titles_then`] takes them, as many as it has
    /// room for. They're what it's played from now: a source it kept (the
    /// same title played again) goes, and so does what's left of the list
    /// before them, though none follow. What was added by hand stays, first.
    /// Only while `session` holds its queue, else [`QueueError::NotFound`]:
    /// another title may play where it is now.
    pub async fn queue_then(&self, session: Uuid, changer: &Changer, works: &[Uuid]) -> Result<(), QueueError> {
        let (profile, access, group) = self.queue_change_start(session, changer, true)?;
        let access = self.queue_access(profile, access).await?;
        let titles = self.titles_then(profile, &access, &group, works).await?;
        drop(self.put_beside(session, changer, None, &titles, Some(At::Then))?);
        Ok(())
    }

    /// Entries for `titles`, added by `profile` from `device`.
    fn entries_of(&self, titles: &[QueueTitle], profile: Uuid, device: &str) -> Vec<Entry> {
        titles
            .iter()
            .map(|t| Entry::of(self.new_id(), t, Some(AddedBy { profile, device: device.to_owned() })))
            .collect()
    }

    /// Puts `works` first in the queue, to follow a title about to be sent
    /// to play in place of what `session` plays (Jellyfin's `PlayNow` with
    /// several titles): as [`Playback::queue_add`] with [`At::Next`], but
    /// those of the other kind go in the queue of theirs its device takes
    /// up next, rather than being refused.
    pub async fn queue_to_follow(
        &self,
        session: Uuid,
        changer: &Changer,
        works: &[Uuid],
    ) -> Result<QueueUndo, QueueError> {
        self.queue_beside(session, changer, works, Some(At::Next)).await
    }

    async fn queue_beside(
        &self,
        session: Uuid,
        changer: &Changer,
        works: &[Uuid],
        at: Option<At>,
    ) -> Result<QueueUndo, QueueError> {
        let (profile, access, group) = self.queue_change_start(session, changer, true)?;
        let access = self.queue_access(profile, access).await?;
        let titles = self.titles_to_add(profile, &access, &group, works).await?;
        self.put_beside(session, changer, None, &titles, at)
    }

    /// What follows the first title of a Play shuffled (Jellyfin's
    /// `PlayShuffle`), which `session` plays by now, `works` in the order
    /// [`Playback::queue_shuffled`] gave: in place of its queue, as
    /// [`Playback::queue_replace_shuffled`] has it.
    pub async fn queue_shuffled_after(
        &self,
        session: Uuid,
        changer: &Changer,
        works: &[Uuid],
    ) -> Result<(), QueueError> {
        self.queue_beside(session, changer, works, None).await.map(drop)
    }

    /// Puts `titles` in `session`'s queue and the one of the other kind its
    /// device takes up next ([`Queues::put_by_kind`]), `kind` (else the
    /// session's queue's) first.
    fn put_beside(
        &self,
        session: Uuid,
        changer: &Changer,
        kind: Option<QueueKind>,
        titles: &[QueueTitle],
        at: Option<At>,
    ) -> Result<QueueUndo, QueueError> {
        let Changer::Own { device: name } = changer else { return Err(QueueError::NotAllowed) };
        let now = self.now_elapsed();
        let undo = {
            let mut state = self.queues();
            let queue = state.queues.changeable(session, changer, true)?;
            if at == Some(At::Then) && queue.session != Some(session) {
                return Err(QueueError::NotFound);
            }
            let (profile, device, access, holder) = (queue.profile, queue.device, queue.access.clone(), queue.session);
            let kind = kind.unwrap_or(queue.kind);
            let added = self.entries_of(titles, profile, name);
            state.queues.put_by_kind(profile, holder, device, &access, now, kind, added, at)?
        };
        if !undo.0.is_empty() {
            self.queue_changed(session);
        }
        Ok(undo)
    }

    /// What a change put in (`undo`) was for a command that went
    /// unanswered, which may or may not have played: it stays, and a queue
    /// it made quiet for an idle device is said by its next session.
    pub fn queue_unanswered(&self, undo: QueueUndo) {
        let mut state = self.queues();
        for change in undo.0 {
            let Some((_, _, set)) = change.kept else { continue };
            let kept = |q: &&mut Queue| q.key == change.key && q.session.is_none() && q.stamp == set;
            if let Some(queue) = state.queues.all.iter_mut().find(kept) {
                queue.quiet = false;
            }
        }
    }

    /// Takes out again what a change put in (`undo`): the entries it added
    /// that are still there, and Play shuffled's queue put back if nothing
    /// changed it since.
    pub fn queue_undo(&self, undo: QueueUndo) {
        let changed = self.queues().queues.undo(undo);
        for session in changed {
            self.queue_changed(session);
        }
    }

    /// Takes the entry `entry` out of `session`'s queue: by its profile or
    /// an administrator. One already gone answers the queue as it is.
    pub async fn queue_remove(&self, session: Uuid, changer: &Changer, entry: Uuid) -> Result<QueueView, QueueError> {
        self.queue_change_start(session, changer, false)?;
        let removed = {
            let mut state = self.queues();
            let queue = state.queues.changeable(session, changer, false)?;
            let before = queue.next.len();
            queue.next.retain(|e| e.id != entry);
            let removed = queue.next.len() != before;
            if removed {
                queue.changed();
            }
            removed
        };
        if removed {
            self.queue_changed(session);
        }
        self.queue_held(session).await
    }

    /// Moves the entry `entry` after the entry `after`, or first: by the
    /// session's profile. Either gone answers [`QueueError::Conflict`] with
    /// the queue.
    pub async fn queue_move(
        &self,
        session: Uuid,
        changer: &Changer,
        entry: Uuid,
        after: Option<Uuid>,
    ) -> Result<QueueView, QueueError> {
        self.queue_change_start(session, changer, true)?;
        let moved = {
            let mut state = self.queues();
            let queue = state.queues.changeable(session, changer, true)?;
            let from = queue.next.iter().position(|e| e.id == entry);
            let to_after = after.map(|a| queue.next.iter().position(|e| e.id == a));
            match (from, to_after) {
                (Some(_), Some(_)) if after == Some(entry) => Some(false),
                (Some(from), None) => {
                    let moving = queue.next.remove(from);
                    queue.next.insert(0, moving);
                    queue.changed();
                    Some(true)
                }
                (Some(from), Some(Some(_))) => {
                    let moving = queue.next.remove(from);
                    let at = queue.next.iter().position(|e| Some(e.id) == after).map_or(queue.next.len(), |a| a + 1);
                    queue.next.insert(at, moving);
                    queue.changed();
                    Some(true)
                }
                _ => None,
            }
        };
        match moved {
            Some(true) => {
                self.queue_changed(session);
                self.queue_held(session).await
            }
            Some(false) => self.queue_held(session).await,
            None => Err(QueueError::Conflict(Box::new(self.queue_held(session).await?))),
        }
    }

    /// Empties Up next: the source stays. By the session's profile or an
    /// administrator.
    pub async fn queue_clear(&self, session: Uuid, changer: &Changer) -> Result<QueueView, QueueError> {
        self.queue_change_start(session, changer, false)?;
        let cleared = {
            let mut state = self.queues();
            let queue = state.queues.changeable(session, changer, false)?;
            let had = !queue.next.is_empty();
            queue.next.clear();
            if had {
                queue.changed();
            }
            had
        };
        if cleared {
            self.queue_changed(session);
        }
        self.queue_held(session).await
    }

    /// Puts Up next in a random order, once: by the session's profile.
    /// Fewer than two entries is no change.
    pub async fn queue_shuffle(&self, session: Uuid, changer: &Changer) -> Result<QueueView, QueueError> {
        self.queue_change_start(session, changer, true)?;
        let shuffled = {
            let mut state = self.queues();
            let queue = state.queues.changeable(session, changer, true)?;
            let some = queue.next.len() > 1;
            if some {
                shuffle(&mut queue.next, self.inner_context());
                queue.changed();
            }
            some
        };
        if shuffled {
            self.queue_changed(session);
        }
        self.queue_held(session).await
    }

    /// Play shuffled (Jellyfin's `PlayShuffle`): replaces `session`'s queue
    /// with `works`' titles in a random order and no source. The first is
    /// what the caller plays now, given back; the rest are Up next. Titles
    /// of the other kind (tracks, to one that plays a film) make a new
    /// queue, which the device's next session of that kind takes up. By
    /// the session's profile. With what it replaced, for
    /// [`Playback::queue_undo`].
    pub async fn queue_replace_shuffled(
        &self,
        session: Uuid,
        changer: &Changer,
        works: &[Uuid],
    ) -> Result<(Uuid, QueueUndo), QueueError> {
        let (profile, access, group) = self.queue_change_start(session, changer, true)?;
        let access = self.queue_access(profile, access).await?;
        let titles = self.titles_of(profile, &access, &group, works, true).await?;
        let (first, rest) = titles.split_first().ok_or(QueueError::NotFound)?;
        Ok((first.id, self.put_beside(session, changer, QueueKind::of(&first.kind), rest, None)?))
    }

    /// The titles Play shuffled plays of `works` for `profile`, in a random
    /// order, for a player with no queue the server holds (an idle cast
    /// device). The change is counted.
    pub async fn queue_shuffled(&self, profile: Uuid, works: &[Uuid], access: Access) -> Result<Vec<Uuid>, QueueError> {
        Ok(self.shuffled_titles(profile, works, access).await?.into_iter().map(|t| t.id).collect())
    }

    async fn shuffled_titles(
        &self,
        profile: Uuid,
        works: &[Uuid],
        access: Access,
    ) -> Result<Vec<QueueTitle>, QueueError> {
        {
            let now = self.now_elapsed();
            self.queues().queues.count_change(profile, now)?;
        }
        let access = self.queue_access(profile, access).await?;
        let titles = self.titles_of(profile, &access, &[], works, true).await?;
        if titles.is_empty() {
            return Err(QueueError::NotFound);
        }
        Ok(titles)
    }

    /// Play shuffled to the device `device`, playing nothing for `profile`
    /// now: the queue it takes up next (its live session's, else one kept
    /// for it) becomes `works`' titles in a random order after the first,
    /// which the caller plays, given back. With what it replaced, for
    /// [`Playback::queue_undo`].
    pub async fn queue_shuffled_for_device(
        &self,
        profile: Uuid,
        device: Uuid,
        device_name: &str,
        works: &[Uuid],
        access: Access,
    ) -> Result<(Uuid, QueueUndo), QueueError> {
        if let Some(session) = self.live_session_of(profile, device) {
            let changer = Changer::Own { device: device_name.to_owned() };
            return self.queue_replace_shuffled(session, &changer, works).await;
        }
        let titles = self.shuffled_titles(profile, works, access.clone()).await?;
        let (first, rest) = titles.split_first().ok_or(QueueError::NotFound)?;
        let kind = QueueKind::of(&first.kind).ok_or(QueueError::NotQueueable)?;
        let added = self.entries_of(rest, profile, device_name);
        let now = self.now_elapsed();
        let undo = self.queues().queues.put_by_kind(profile, None, device, &access, now, kind, added, None)?;
        Ok((first.id, undo))
    }

    /// Adds `works` to the queue the device `device` takes up next for
    /// `profile`, `at` its front or its end: its live session's, else one
    /// kept for it, else a new one kept for it, which its next session
    /// picks up without saying so unless what it was for went unanswered
    /// (Jellyfin's `PlayNow` with several titles, or `PlayNext`, to an
    /// idle player). Titles of both kinds go each in their kind's queue, as
    /// each is picked up by a play of its kind. What it added, for
    /// [`Playback::queue_undo`].
    pub async fn queue_for_device(
        &self,
        profile: Uuid,
        device: Uuid,
        device_name: &str,
        works: &[Uuid],
        access: Access,
        at: At,
    ) -> Result<QueueUndo, QueueError> {
        if let Some(session) = self.live_session_of(profile, device) {
            let changer = Changer::Own { device: device_name.to_owned() };
            return self.queue_beside(session, &changer, works, Some(at)).await;
        }
        {
            let now = self.now_elapsed();
            self.queues().queues.count_change(profile, now)?;
        }
        let access = self.queue_access(profile, access).await?;
        let added = self.entries_of(&self.titles_to_add(profile, &access, &[], works).await?, profile, device_name);
        let Some(kind) = added.first().map(Entry::queue_kind) else { return Ok(QueueUndo::default()) };
        let now = self.now_elapsed();
        self.queues().queues.put_by_kind(profile, None, device, &access, now, kind, added, Some(at))
    }

    /// Makes `session`'s queue a watching-together group's (phase 1e): the
    /// group's queue is the one its first player had, and a title is added
    /// only if every one of `others`, the group's other profiles, sees it.
    pub fn set_queue_group(&self, session: Uuid, others: Vec<Uuid>) {
        if let Some(queue) = self.queues().queues.of_mut(session) {
            let profile = queue.profile;
            queue.group = others.into_iter().filter(|p| *p != profile).collect();
            queue.group.sort_unstable();
            queue.group.dedup();
        }
    }

    /// Someone touched `session` (a key, a tap, a remote's command):
    /// autoplay's run starts again.
    pub fn queue_touched_session(&self, session: Uuid) {
        self.queues().queues.touched(session);
    }

    /// A Jellyfin app's own queue, as its report gives it (`NowPlayingQueue`):
    /// `works` in order, `now` the one playing. Shown read only.
    pub fn app_queue(&self, session: Uuid, works: &[Uuid], now: Option<Uuid>) {
        let changed = {
            let mut state = self.queues();
            let Some(queue) = state.queues.of_mut(session) else { return };
            let at = now.and_then(|n| works.iter().position(|w| *w == n));
            let after: Vec<Uuid> = match at {
                Some(at) => works[at + 1..].iter().copied().take(QUEUE_AT_MOST).collect(),
                None => works.iter().copied().take(QUEUE_AT_MOST).collect(),
            };
            let same = queue.held_by == HeldBy::App && queue.next.iter().map(|e| e.work).eq(after.iter().copied());
            // An app that plays one title has no queue of its own to show:
            // the server's stays.
            let none = queue.held_by == HeldBy::Server && after.is_empty();
            if same || none {
                false
            } else {
                queue.held_by = HeldBy::App;
                queue.source = None;
                queue.next = after
                    .into_iter()
                    .map(|work| Entry {
                        id: self.new_id(),
                        work,
                        kind: EntryKind::Film,
                        title: String::new(),
                        show: None,
                        show_id: None,
                        season: None,
                        episode: None,
                        last_episode: None,
                        duration_ms: None,
                        added_by: None,
                        from_list: false,
                    })
                    .collect();
                queue.changed();
                true
            }
        };
        if changed {
            self.queue_changed(session);
        }
    }

    /// What plays after `session`, for its report's answer near the end:
    /// Up next's first entry the profile sees, else the source's next.
    pub(crate) async fn whats_next(&self, session: Uuid) -> Option<WhatsNext> {
        let (run, held, after_extra) = {
            let state = self.queues();
            let queue = state.queues.of(session)?;
            (queue.run, queue.held_by, queue.after_extra)
        };
        // Nothing follows an extra or a trailer on its own.
        if held == HeldBy::App || after_extra {
            return None;
        }
        let view = match self.queue(session).await {
            Ok(view) => view,
            Err(err) => {
                tracing::debug!(%session, "what plays next can't be worked out: {err}");
                return None;
            }
        };
        let (entry, from_source) = match view.next.first() {
            Some(entry) => (entry.clone(), false),
            None => (view.source.as_ref()?.next.first()?.clone(), true),
        };
        let still_watching = view.autoplay && run >= STILL_WATCHING_AFTER;
        Some(WhatsNext { entry, from_source, autoplay: view.autoplay && !still_watching, still_watching })
    }

    /// Hides from `profile`'s queues what `access` no longer sees: limits
    /// changed apply to what's queued at once.
    pub(crate) async fn queues_unseen(&self, profile: Uuid, access: &Access) {
        // Those kept for a device too, which its next session picks up.
        let queues: Vec<(u64, Vec<Uuid>)> = {
            let state = self.queues();
            state
                .queues
                .all
                .iter()
                .filter(|q| q.profile == profile)
                .map(|q| (q.key, q.now.iter().chain(&q.next).map(|e| e.work).collect()))
                .collect()
        };
        for (key, works) in queues {
            let seen = match self.inner_catalog().queue_titles(access, &works).await {
                Ok(seen) => seen,
                Err(err) => {
                    tracing::warn!("a queue can't be checked against its profile's limits: {err}");
                    continue;
                }
            };
            let hidden = unseen(&works, |w| seen.iter().any(|t| t.id == *w));
            let changed = {
                let mut state = self.queues();
                match state.queues.all.iter_mut().find(|q| q.key == key) {
                    Some(queue) if queue.hidden != hidden => {
                        queue.hidden = hidden;
                        queue.changed();
                        queue.session
                    }
                    _ => None,
                }
            };
            if let Some(session) = changed {
                self.queue_changed(session);
            }
        }
    }

    /// Counts the change and reads what checking it needs: the queue's
    /// profile, its access as kept, and its group.
    fn queue_change_start(
        &self,
        session: Uuid,
        changer: &Changer,
        own: bool,
    ) -> Result<(Uuid, Access, Vec<Uuid>), QueueError> {
        let now = self.now_elapsed();
        let mut state = self.queues();
        let queue = state.queues.changeable(session, changer, own)?;
        let found = (queue.profile, queue.access.clone(), queue.group.clone());
        let counted = match changer {
            Changer::Own { .. } => found.0,
            Changer::Admin { profile } => *profile,
        };
        state.queues.count_change(counted, now)?;
        Ok(found)
    }
}

/// Whether `episode`, which began to play at `since`, is being seen
/// again: seen more than once, a place kept since it was seen, or seen
/// before this play began (its first minute keeps no place).
fn seen_again(episode: &catalog::ShowEpisode, since: i64) -> bool {
    episode.times_watched > 1
        || (episode.watched && (episode.resume.is_some() || episode.last_watched.is_some_and(|at| at < since)))
}

/// The works of `works` not `seen`, each once, in one order: two lists
/// of them compare alike.
fn unseen(works: &[Uuid], seen: impl Fn(&Uuid) -> bool) -> Vec<Uuid> {
    let mut hidden: Vec<Uuid> = works.iter().filter(|w| !seen(w)).copied().collect();
    hidden.sort_unstable();
    hidden.dedup();
    hidden
}

fn shuffle<T>(entries: &mut [T], context: &context::Context) {
    for i in (1..entries.len()).rev() {
        let j = usize::try_from(context.random().u64() % (i as u64 + 1)).unwrap_or(0);
        entries.swap(i, j);
    }
}

fn view(session: Uuid, queue: &Queue, autoplay: bool) -> QueueView {
    QueueView {
        session,
        version: queue.version,
        kind: queue.kind,
        now: queue.now.clone().filter(|n| !queue.hidden.contains(&n.work)),
        next: queue.visible(&queue.next).cloned().collect(),
        source: queue.source.as_ref().map(|s| SourceView {
            kind: s.kind,
            id: s.id,
            title: s.title.clone(),
            next: s.shown.clone(),
        }),
        held_by: queue.held_by,
        autoplay,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_episode_seen_before_its_play_began_is_seen_again_from_the_start() {
        let seen = |times: i64, at: i64| catalog::ShowEpisode {
            watched: true,
            times_watched: times,
            last_watched: Some(at),
            ..catalog::ShowEpisode::default()
        };
        // Its first minute: no place yet, but seen before the play began.
        assert!(seen_again(&seen(1, 100), 200));
        // Seen for the first time in this play: not again.
        assert!(!seen_again(&seen(1, 300), 200));
        assert!(!seen_again(&catalog::ShowEpisode::default(), 200));
        // Seen again to its end.
        assert!(seen_again(&seen(2, 300), 200));
    }

    fn takeover(session: u128, device: u128, work: u128) -> Takeover {
        Takeover {
            session: Uuid::from_u128(session),
            profile: Uuid::from_u128(1),
            device: Uuid::from_u128(device),
            kind: QueueKind::Video,
            work: Uuid::from_u128(work),
            entry_kind: EntryKind::Film,
            title: "Heat".into(),
            duration_ms: Some(1000),
            access: Access::everything(),
            entry: None,
            from: None,
            autoplayed: false,
            from_sessions: Vec::new(),
            app: false,
            extra: false,
            at_ms: 0,
            anew: false,
            waited_for: None,
        }
    }

    fn entry(id: u128, work: u128) -> Entry {
        Entry {
            id: Uuid::from_u128(id),
            work: Uuid::from_u128(work),
            kind: EntryKind::Film,
            title: format!("Film {work}"),
            show: None,
            show_id: None,
            season: None,
            episode: None,
            last_episode: None,
            duration_ms: None,
            added_by: None,
            from_list: false,
        }
    }

    fn ids() -> impl Fn() -> Uuid {
        let next = std::sync::atomic::AtomicU64::new(1000);
        move || Uuid::from_u128(u128::from(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)))
    }

    #[test]
    fn a_queue_goes_with_the_session_replacing_it() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(100);
        assert_eq!(queues.take_over(takeover(10, 1, 100), now, ids()), None);
        queues.of_mut(Uuid::from_u128(10)).unwrap().next = vec![entry(1, 101), entry(2, 102)];
        // The next title, named by its entry.
        let mut next = takeover(11, 1, 102);
        next.entry = Some(Uuid::from_u128(2));
        next.from_sessions = vec![Uuid::from_u128(10)];
        queues.take_over(next, now, ids());
        let queue = queues.of(Uuid::from_u128(11)).unwrap();
        assert_eq!(queue.now.as_ref().map(|n| n.id), Some(Uuid::from_u128(2)));
        assert_eq!(queue.next.iter().map(|e| e.id).collect::<Vec<_>>(), vec![Uuid::from_u128(1)], "those before stay");
        assert!(queues.of(Uuid::from_u128(10)).is_none());
    }

    #[test]
    fn a_queue_left_is_kept_for_the_device_fifteen_minutes() {
        let mut queues = Queues::default();
        let start = Duration::from_secs(100);
        queues.take_over(takeover(10, 1, 100), start, ids());
        queues.of_mut(Uuid::from_u128(10)).unwrap().next = vec![entry(1, 101), entry(2, 102), entry(3, 103)];
        queues.left(Uuid::from_u128(10), start);
        // Another device of the profile doesn't take it.
        assert_eq!(queues.take_over(takeover(11, 2, 100), start, ids()), None);
        assert!(queues.of(Uuid::from_u128(11)).unwrap().next.is_empty());
        // The device's next session does, and says so once.
        let later = start + Duration::from_secs(60);
        assert_eq!(queues.take_over(takeover(12, 1, 105), later, ids()), Some(3));
        assert_eq!(queues.of(Uuid::from_u128(12)).unwrap().next.len(), 3);
        // Left again, it's forgotten after fifteen minutes.
        queues.left(Uuid::from_u128(12), later);
        queues.forget(later + KEPT_FOR - Duration::from_secs(1));
        assert!(queues.all.iter().any(|q| q.session.is_none()));
        queues.forget(later + KEPT_FOR);
        assert!(queues.all.iter().all(|q| q.session.is_some()));
        assert_eq!(queues.take_over(takeover(13, 1, 105), later + KEPT_FOR, ids()), None);
        assert!(queues.of(Uuid::from_u128(13)).unwrap().next.is_empty());
    }

    #[test]
    fn played_from_elsewhere_the_source_changes_and_up_next_stays() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        let mut first = takeover(10, 1, 100);
        let collection = SourceRef { kind: SourceKind::Collection, id: Uuid::from_u128(50), at: None };
        first.from = Some((collection, "Heat and more".into()));
        queues.take_over(first, now, ids());
        queues.of_mut(Uuid::from_u128(10)).unwrap().next = vec![entry(1, 101)];
        let mut again = takeover(11, 1, 200);
        again.from_sessions = vec![Uuid::from_u128(10)];
        queues.take_over(again, now, ids());
        let queue = queues.of(Uuid::from_u128(11)).unwrap();
        assert!(queue.source.is_none(), "a film played from its page has no source");
        assert_eq!(queue.next.len(), 1);
    }

    #[test]
    fn an_extra_keeps_the_source_for_the_title_after_it() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        let mut first = takeover(10, 1, 100);
        let collection = SourceRef { kind: SourceKind::Collection, id: Uuid::from_u128(50), at: Some(4) };
        first.from = Some((collection, "Heat and more".into()));
        queues.take_over(first, now, ids());
        let mut trailer = takeover(11, 1, 200);
        trailer.extra = true;
        trailer.from_sessions = vec![Uuid::from_u128(10)];
        queues.take_over(trailer, now, ids());
        // The source is where it was: after the title before the extra.
        let place = |queues: &Queues, session: u128| {
            queues.of(Uuid::from_u128(session)).unwrap().source.as_ref().map(|s| (s.id, s.last))
        };
        let before = Some((Uuid::from_u128(50), Some((Uuid::from_u128(100), Some(4)))));
        assert_eq!(place(&queues, 11), before);
        // The source's next title carries on with it.
        let source = queues.of_mut(Uuid::from_u128(11)).unwrap().source.as_mut().unwrap();
        (source.shown, source.shown_at) = (vec![entry(1, 101)], vec![5]);
        let mut next = takeover(12, 1, 101);
        next.entry = Some(Uuid::from_u128(1));
        next.from_sessions = vec![Uuid::from_u128(11)];
        queues.take_over(next, now, ids());
        let next = Some((Uuid::from_u128(50), Some((Uuid::from_u128(101), Some(5)))));
        assert_eq!(place(&queues, 12), next);
        // Two trailers, then the title they interrupted, played from its
        // page: it's still the source's.
        for (session, work, extra) in [(20, 200, true), (21, 201, true), (22, 101, false)] {
            let mut play = takeover(session, 1, work);
            play.extra = extra;
            play.from_sessions = vec![Uuid::from_u128(if session == 20 { 12 } else { session - 1 })];
            queues.take_over(play, now, ids());
            assert_eq!(place(&queues, session), next, "{session}");
        }
        // A film played from its page still leaves it with none.
        let mut film = takeover(13, 1, 300);
        film.from_sessions = vec![Uuid::from_u128(22)];
        queues.take_over(film, now, ids());
        assert_eq!(place(&queues, 13), None);
    }

    #[test]
    fn the_same_title_again_keeps_the_source_and_the_run() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        let mut first = takeover(10, 1, 100);
        let collection = SourceRef { kind: SourceKind::Collection, id: Uuid::from_u128(50), at: None };
        first.from = Some((collection, "Heat and more".into()));
        first.autoplayed = true;
        queues.take_over(first, now, ids());
        // A step of Automatic, or a move to a cast: the same title, from
        // nowhere new.
        let mut step = takeover(11, 1, 100);
        step.from_sessions = vec![Uuid::from_u128(10)];
        queues.take_over(step, now, ids());
        let queue = queues.of(Uuid::from_u128(11)).unwrap();
        assert_eq!(queue.source.as_ref().map(|s| s.id), Some(Uuid::from_u128(50)));
        assert_eq!(queue.run, 1);
        // A reload: the device picks it up for the same title, which keeps
        // its source, and autoplay's run starts again.
        queues.left(Uuid::from_u128(11), now);
        queues.take_over(takeover(12, 1, 100), now + Duration::from_secs(60), ids());
        let queue = queues.of(Uuid::from_u128(12)).unwrap();
        assert_eq!(queue.source.as_ref().map(|s| s.id), Some(Uuid::from_u128(50)));
        assert_eq!(queue.run, 0);
    }

    #[test]
    fn the_same_episode_played_anew_began_again_and_one_carried_on_didnt() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        let show = SourceRef { kind: SourceKind::Show, id: Uuid::from_u128(50), at: None };
        let mut first = takeover(10, 1, 100);
        first.from = Some((show, "Severance".into()));
        first.at_ms = 1000;
        queues.take_over(first, now, ids());
        let since = |queues: &Queues, session: u128| {
            queues.of(Uuid::from_u128(session)).unwrap().source.as_ref().map(|s| s.last_since)
        };
        // A track change carries the play on, as a move to a cast does.
        let mut carried = takeover(11, 1, 100);
        carried.from_sessions = vec![Uuid::from_u128(10)];
        carried.at_ms = 2000;
        queues.take_over(carried, now, ids());
        assert_eq!(since(&queues, 11), Some(1000));
        // Play again: it began anew.
        let mut again = takeover(12, 1, 100);
        again.from_sessions = vec![Uuid::from_u128(11)];
        (again.at_ms, again.anew) = (3000, true);
        queues.take_over(again, now, ids());
        assert_eq!(since(&queues, 12), Some(3000));
    }

    #[test]
    fn a_session_that_ended_is_taken_over_by_one_naming_it() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        // A cast's first try, on a device id of its own, ends before the
        // next: the next names it, on another device id.
        queues.take_over(takeover(10, 7, 100), now, ids());
        let first = queues.of_mut(Uuid::from_u128(10)).unwrap();
        first.next = vec![entry(1, 101), entry(2, 102)];
        first.run = 2;
        queues.left(Uuid::from_u128(10), now);
        let mut retry = takeover(11, 8, 100);
        retry.from_sessions = vec![Uuid::from_u128(10)];
        assert_eq!(queues.take_over(retry, now, ids()), None, "a move, not a queue from earlier");
        let queue = queues.of(Uuid::from_u128(11)).unwrap();
        assert_eq!(queue.next.len(), 2);
        assert_eq!(queue.run, 2, "the same viewing: autoplay's run goes on");
        // Picked up later by the device, it's a new viewing.
        queues.left(Uuid::from_u128(11), now);
        queues.take_over(takeover(12, 8, 100), now, ids());
        assert_eq!(queues.of(Uuid::from_u128(12)).unwrap().run, 0);
    }

    #[test]
    fn a_queue_is_taken_once_the_session_plays_and_stays_if_it_never_does() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        queues.take_over(takeover(10, 7, 100), now, ids());
        let first = queues.of_mut(Uuid::from_u128(10)).unwrap();
        first.next = vec![entry(1, 101)];
        first.run = 2;
        let try_of = |session: u128| {
            let mut one = takeover(session, session, 100);
            one.from_sessions = vec![Uuid::from_u128(10)];
            one
        };
        // One that ends before it plays leaves the queue where it is.
        queues.take_over_once_it_plays(try_of(11), now);
        assert!(queues.of(Uuid::from_u128(11)).is_none());
        queues.left(Uuid::from_u128(11), now);
        assert!(!queues.plays(Uuid::from_u128(11), ids()));
        assert_eq!(queues.of(Uuid::from_u128(10)).unwrap().next.len(), 1);
        // One that plays takes it as it is by then, though its session ended
        // to make room as this one started, and this one was slow to.
        queues.take_over_once_it_plays(try_of(12), now);
        queues.of_mut(Uuid::from_u128(10)).unwrap().next.push(entry(2, 102));
        queues.left(Uuid::from_u128(10), now);
        assert!(queues.plays(Uuid::from_u128(12), ids()));
        let queue = queues.of(Uuid::from_u128(12)).unwrap();
        assert_eq!((queue.next.len(), queue.run), (2, 2));
        assert!(queues.of(Uuid::from_u128(10)).is_none() && queues.waiting.is_empty());
    }

    #[test]
    fn a_queue_waited_for_is_taken_from_its_devices_next_session_and_from_no_other_device() {
        let now = Duration::from_secs(1);
        let next = |session: u128, device: u128, from: u128| {
            let mut one = takeover(session, device, 100);
            one.from_sessions = vec![Uuid::from_u128(from)];
            one
        };
        let start = || {
            let mut queues = Queues::default();
            queues.take_over(takeover(10, 7, 100), now, ids());
            queues.of_mut(Uuid::from_u128(10)).unwrap().next = vec![entry(1, 101)];
            queues.take_over_once_it_plays(next(12, 12, 10), now);
            queues
        };
        // The browser changes quality while the cast loads.
        let mut queues = start();
        queues.take_over(next(11, 7, 10), now, ids());
        queues.left(Uuid::from_u128(10), now);
        assert!(queues.plays(Uuid::from_u128(12), ids()));
        assert_eq!(queues.of(Uuid::from_u128(12)).unwrap().next.len(), 1);
        // It goes on to its next title: that one is next again, and the
        // source goes on from the one cast. What was added since stays.
        let mut queues = Queues::default();
        let list = SourceRef { kind: SourceKind::Playlist, id: Uuid::from_u128(50), at: Some(3) };
        let from = Some((list, "Mine".to_owned()));
        queues.take_over(Takeover { from, ..takeover(10, 7, 100) }, now, ids());
        queues.of_mut(Uuid::from_u128(10)).unwrap().next = vec![entry(1, 101), entry(2, 102)];
        queues.take_over_once_it_plays(next(12, 12, 10), now);
        let on = Takeover { entry: Some(Uuid::from_u128(1)), autoplayed: true, ..next(11, 7, 10) };
        queues.take_over(Takeover { work: Uuid::from_u128(101), ..on }, now, ids());
        queues.of_mut(Uuid::from_u128(11)).unwrap().next.push(entry(3, 103));
        assert!(queues.plays(Uuid::from_u128(12), ids()));
        let queue = queues.of(Uuid::from_u128(12)).unwrap();
        assert_eq!(queue.now.as_ref().unwrap().work, Uuid::from_u128(100));
        assert_eq!(queue.next.iter().map(|e| e.id.as_u128()).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(queue.source.as_ref().unwrap().last, Some((Uuid::from_u128(100), Some(3))));
        // It went to another device first: that one keeps it.
        let mut queues = start();
        queues.take_over(next(13, 13, 10), now, ids());
        assert!(queues.plays(Uuid::from_u128(12), ids()));
        assert!(queues.of(Uuid::from_u128(12)).unwrap().next.is_empty());
        assert_eq!(queues.of(Uuid::from_u128(13)).unwrap().next.len(), 1);
    }

    #[test]
    fn a_jellyfin_apps_session_holds_its_own_queue() {
        let mut queues = Queues::default();
        let mut app = takeover(10, 1, 100);
        app.app = true;
        queues.take_over(app, Duration::from_secs(1), ids());
        assert_eq!(queues.of(Uuid::from_u128(10)).unwrap().held_by, HeldBy::App);
    }

    #[test]
    fn a_track_starts_a_queue_of_its_own() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        queues.take_over(takeover(10, 1, 100), now, ids());
        queues.of_mut(Uuid::from_u128(10)).unwrap().next = vec![entry(1, 101)];
        let mut track = takeover(11, 1, 300);
        track.kind = QueueKind::Audio;
        track.from_sessions = vec![Uuid::from_u128(10)];
        queues.take_over(track, now, ids());
        assert!(queues.of(Uuid::from_u128(11)).unwrap().next.is_empty());
    }

    #[test]
    fn a_queue_of_the_other_kind_named_falls_back_to_the_devices_kept_one() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        // A film's queue, left with the device.
        queues.take_over(takeover(10, 1, 100), now, ids());
        queues.of_mut(Uuid::from_u128(10)).unwrap().next = vec![entry(1, 101), entry(2, 102)];
        queues.left(Uuid::from_u128(10), now);
        // Then a track on it, whose queue a film replaces.
        let mut track = takeover(11, 1, 300);
        track.kind = QueueKind::Audio;
        queues.take_over(track, now, ids());
        let mut film = takeover(12, 1, 103);
        film.from_sessions = vec![Uuid::from_u128(11)];
        assert_eq!(queues.take_over(film, now, ids()), Some(2), "the film's queue from earlier");
        assert_eq!(queues.of(Uuid::from_u128(12)).unwrap().next.len(), 2);
        assert_eq!(queues.of(Uuid::from_u128(11)).unwrap().kind, QueueKind::Audio, "the track's stays its own");
    }

    #[test]
    fn a_kept_queue_given_more_for_the_device_is_picked_up_quietly() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        queues.take_over(takeover(10, 1, 100), now, ids());
        queues.of_mut(Uuid::from_u128(10)).unwrap().next = vec![entry(1, 101)];
        queues.left(Uuid::from_u128(10), now);
        // A track's queue kept for it too, before the film's in the list.
        let mut track = takeover(9, 1, 300);
        track.kind = QueueKind::Audio;
        let album = SourceRef { kind: SourceKind::Playlist, id: Uuid::from_u128(50), at: None };
        track.from = Some((album, "Mine".into()));
        queues.take_over(track, now, ids());
        queues.of_mut(Uuid::from_u128(9)).unwrap().next = vec![Entry { kind: EntryKind::Track, ..entry(3, 301) }];
        queues.left(Uuid::from_u128(9), now);
        queues.all.rotate_right(1);
        let (sam, device) = (Uuid::from_u128(1), Uuid::from_u128(1));
        let added = vec![entry(2, 102)];
        let undo =
            queues.put_for_device(sam, device, QueueKind::Video, Access::everything(), now, added, Some(At::Last));
        assert!(undo.unwrap().unwrap().kept.is_some());
        assert_eq!(queues.all.len(), 2, "the track's stays, and no new one");
        // A list of films with a track: the track's queue goes on from its own source after.
        let added = vec![Entry { kind: EntryKind::Track, ..entry(4, 302) }];
        let then = Some(At::Then);
        drop(queues.put_for_device(sam, device, QueueKind::Audio, Access::everything(), now, added, then).unwrap());
        let tracks = queues.all.iter().find(|q| q.kind == QueueKind::Audio).unwrap();
        assert_eq!(tracks.next.iter().map(|e| e.work.as_u128()).collect::<Vec<_>>(), [301, 302]);
        assert_eq!(tracks.source.as_ref().map(|s| s.id), Some(album.id));
        assert_eq!(queues.take_over(takeover(11, 1, 105), now, ids()), None);
        let queue = queues.of(Uuid::from_u128(11)).unwrap();
        assert_eq!(queue.next.iter().map(|e| e.work.as_u128()).collect::<Vec<_>>(), [101, 102]);
    }

    #[test]
    fn nothing_put_in_is_no_change() {
        let mut queues = Queues::default();
        queues.take_over(takeover(10, 1, 100), Duration::from_secs(1), ids());
        let queue = queues.of_mut(Uuid::from_u128(10)).unwrap();
        let version = queue.version;
        assert!(queue.put(Vec::new(), Some(At::Next)).unwrap().is_none());
        assert_eq!(queue.version, version);
        assert!(matches!(queue.put(vec![entry(1, 101); QUEUE_AT_MOST + 1], Some(At::Last)), Err(QueueError::Full)));
        let track = Entry { kind: EntryKind::Track, ..entry(1, 101) };
        assert!(matches!(queue.put(vec![track], Some(At::Last)), Err(QueueError::Kind)));
    }

    #[test]
    fn a_list_takes_the_place_of_the_one_before_and_can_be_undone() {
        let mut queues = Queues::default();
        queues.take_over(takeover(10, 1, 100), Duration::from_secs(1), ids());
        let queue = queues.of_mut(Uuid::from_u128(10)).unwrap();
        let works = |queue: &Queue| queue.next.iter().map(|e| e.work.as_u128()).collect::<Vec<_>>();
        drop(queue.put(vec![entry(1, 101), entry(2, 102)], Some(At::Then)).unwrap());
        drop(queue.put(vec![entry(3, 103)], Some(At::Last)).unwrap());
        drop(queue.put(vec![entry(4, 104)], Some(At::Next)).unwrap());
        // Moved among those added by hand, a list's is still the list's.
        queue.next.swap(0, 1);
        assert_eq!(works(queue), [101, 104, 102, 103]);
        let change = queue.put(vec![entry(5, 102), entry(6, 105)], Some(At::Then)).unwrap().unwrap();
        assert_eq!(works(queue), [104, 103, 102, 105]);
        queues.undo(QueueUndo(vec![change]));
        let queue = queues.of_mut(Uuid::from_u128(10)).unwrap();
        assert_eq!(works(queue), [101, 104, 102, 103]);
        // Nothing after its first title: the list before goes all the same.
        assert!(queue.put(Vec::new(), Some(At::Then)).unwrap().is_some());
        assert_eq!(works(queue), [104, 103]);
        // With none before either, it's still the last list played.
        assert!(queue.put(Vec::new(), Some(At::Then)).unwrap().is_some());
        assert_eq!(queue.listed, queue.version);
        // As many as there's room for beside what was added by hand.
        drop(queue.put(vec![entry(7, 106); QUEUE_AT_MOST], Some(At::Then)).unwrap());
        assert_eq!(queue.next.len(), QUEUE_AT_MOST);
        assert_eq!(works(queue)[..3], [104, 103, 106]);
    }

    #[test]
    fn autoplayed_titles_count_until_something_is_touched() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(1);
        queues.take_over(takeover(10, 1, 100), now, ids());
        for session in 11..=13 {
            let mut next = takeover(session, 1, 100 + session);
            next.autoplayed = true;
            next.from_sessions = vec![Uuid::from_u128(session - 1)];
            queues.take_over(next, now, ids());
        }
        assert_eq!(queues.of(Uuid::from_u128(13)).unwrap().run, 3);
        let mut pressed = takeover(14, 1, 200);
        pressed.from_sessions = vec![Uuid::from_u128(13)];
        queues.take_over(pressed, now, ids());
        assert_eq!(queues.of(Uuid::from_u128(14)).unwrap().run, 0);
    }

    #[test]
    fn changes_are_counted_by_profile() {
        let mut queues = Queues::default();
        let now = Duration::from_secs(5);
        let sam = Uuid::from_u128(1);
        for _ in 0..CHANGES_A_SECOND {
            queues.count_change(sam, now).unwrap();
        }
        assert!(matches!(queues.count_change(sam, now), Err(QueueError::TooMany)));
        assert!(queues.count_change(Uuid::from_u128(2), now).is_ok(), "another profile's are its own");
        assert!(queues.count_change(sam, now + Duration::from_secs(1)).is_ok());
    }

    #[test]
    fn only_titles_that_play_are_queued() {
        let title = |kind: &str, date: Option<&str>| QueueTitle {
            id: Uuid::from_u128(1),
            kind: kind.into(),
            title: "x".into(),
            extra_type: None,
            show: None,
            show_id: None,
            season: None,
            episode: None,
            last_episode: None,
            duration: None,
            date: date.map(str::to_owned),
            has_copy: true,
        };
        let today = "2026-11-26";
        assert!(queueable(&title("movie", None), today));
        assert!(queueable(&title("episode", Some("2026-11-26")), today));
        assert!(!queueable(&title("episode", Some("2026-11-27")), today), "still to air");
        assert!(queueable(&title("episode", Some("2026")), today), "a year alone isn't to the day");
        assert!(!queueable(&title("extra", None), today));
        assert!(!queueable(&title("book", None), today));
        assert!(!queueable(&QueueTitle { extra_type: Some("trailer".into()), ..title("movie", None) }, today));
        assert!(!queueable(&QueueTitle { has_copy: false, ..title("movie", None) }, today));
    }
}
