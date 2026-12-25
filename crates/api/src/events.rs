//! The event stream ([api.md](../../../specs/api.md#events)): what the
//! server's parts publish, kept for an hour so a client that reconnects
//! gets what it missed, and streamed to each signed-in client by
//! server-sent events.
//!
//! Each event takes the stream's next number, its `id`. The numbers start
//! at each start from the clock's time (milliseconds × 1024), so they rise
//! across restarts as well: a client back from before a restart is behind
//! what's kept and gets `reset`, and one ahead of the server (the clock was
//! put back) does too. They stay below 2^53, JavaScript's largest exact
//! integer, until the year 2248.
//!
//! The hub also keeps which scans are running, from their `scan_started`
//! and `scan_finished`: a stream that starts afresh, or after `reset`,
//! begins with a `scan_started` for each, so a client knows what's being
//! scanned without asking. Each scan is told by a number of its own, its
//! `scan_started`'s, so that its location's id, shown only to
//! administrators, goes to them alone.
//!
//! The hub starts here, in `api`, the one part that reads it; it moves to
//! a crate of its own when the first other part publishes to it.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use context::Context;
use futures_util::{FutureExt, Stream};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tokio::sync::{broadcast, watch};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::Unchecked;
use crate::error::{ApiError, ErrorCode};
use crate::{AppState, Auth, Viewer};

/// How long events are kept for clients that reconnect.
pub const KEPT_FOR: Duration = Duration::from_secs(60 * 60);
/// The most events kept, whatever their age: a burst bigger than this
/// sends clients that were away `reset` sooner than an hour.
pub const KEPT_AT_MOST: usize = 65_536;
/// How often a comment line keeps proxies from closing a quiet stream.
pub const KEEP_ALIVE: Duration = Duration::from_secs(30);
/// How often a stream checks its sign-in still holds, as it was: one
/// signed out, disabled, switched or no longer an administrator's ends
/// within this (accounts.md#sessions).
pub const CHECK_EVERY: Duration = Duration::from_secs(30);

/// A stream's sign-in, to check it still holds.
pub(crate) struct SignIn {
    pub(crate) auth: Arc<dyn Auth>,
    pub(crate) headers: HeaderMap,
    pub(crate) context: Context,
    pub(crate) unchecked: Unchecked,
    /// Told as sign-ins end ([`accounts::Accounts::sign_ins_ended`]).
    pub(crate) ended: watch::Receiver<()>,
}

impl SignIn {
    /// Waits until it's to be checked: every [`CHECK_EVERY`] on `check`, and
    /// as sign-ins end.
    async fn due(&mut self, check: &mut tokio::time::Interval) {
        tokio::select! {
            _ = check.tick() => {}
            Ok(()) = self.ended.changed() => {}
        }
    }

    /// Whether it's still `viewer`'s; yes when it can't be told now,
    /// until it's gone unchecked [`crate::auth::UNCHECKED_AT_MOST`].
    async fn holds(&mut self, viewer: &Viewer) -> bool {
        match self.auth.check(&self.headers, false).await {
            Err(()) => !self.unchecked.failed(self.context.clock().elapsed()),
            Ok(now) => {
                self.unchecked.checked();
                now.as_ref() == Some(viewer)
            }
        }
    }
}

/// The event types the server sends. More will come: a client ignores a
/// type it doesn't know.
#[derive(Serialize, ToSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    /// The client missed more than the server keeps: it reloads what it
    /// shows, then carries on from this event's `id`.
    Reset,
    /// The server is stopping; the stream ends after this.
    ServerStopping,
    /// A connection's health changed: its `connection` id and `health`
    /// (administrators only).
    ConnectionHealth,
    /// A library was added, changed or removed: its `library` id, with
    /// `files` true when its folders or the files in them did: its works
    /// that changed with them have a `works_changed` of their own.
    LibraryChanged,
    /// Works changed, came or went, by a scan, a recording, a match, a
    /// refresh, labels, details or artwork edited, pictures fetched, or
    /// files probed or forgotten:
    /// `libraries`, the ids of those they're in that the viewer sees (empty when only works
    /// in no library changed), and `library` too when that's one and only
    /// works in it changed; or, without `libraries`, works in any library
    /// may have changed.
    WorksChanged,
    /// A box set changed (its name, summary, parts, poster, or whether it's
    /// hidden): its `box_set` id. Pages showing it ask for it again; a
    /// profile that doesn't see it ignores it.
    BoxSetChanged,
    /// A scan of one of a library's locations began: its `library` id,
    /// `scan`, the scan's own number (the `seq` of the `scan_started` sent
    /// as it began, the same in its `scan_finished` and in those a stream
    /// begins with), and for administrators its `location` id. A
    /// stream that starts afresh, or after `reset`, begins with one for
    /// each scan running then.
    ScanStarted,
    /// That scan ended, however it ended: its `library`, `scan` and, for
    /// administrators, `location`. What it found is in the library by
    /// then; when it may have changed works, a `works_changed` follows,
    /// naming its library and those that hold any of the same titles.
    ScanFinished,
    /// A scan of one of a library's locations was queued, or left the
    /// queue, or its wait changed or ran out: its `library`, whether a
    /// scan of the location is `queued` now (asked for or due, or under
    /// way; null when the queue can't be read), and for administrators its
    /// `location`.
    ScanQueued,
    /// The profile's own data on a work changed (sent to that profile
    /// alone): its `work` id, which `fields` (`watched`, `progress`,
    /// `hidden`, `my_list`, `following`, `rating`), and `profile_seq`, the profile's number for the change
    /// (catalog.md#changes). Home's Continue Watching may have changed
    /// with it.
    WorkChanged,
    /// The active profile should refresh its history and badge.
    Notification,
    /// Backups changed (administrators only): a backup reached a `stage`,
    /// made its `file`, or failed with an `error`; a restore reached a
    /// stage (`restore`); or their settings changed, with none of those.
    BackupsChanged,
    /// Moving in from Plex changed (administrators only): its `state`
    /// (`running`, `waiting_for_plex`, `needs_sign_in`, `stopped`,
    /// `finished`) and the `step` it's on (moving-in.md#progress-and-the-report).
    MovingInChanged,
    /// The profile's own settings changed (sent to that profile alone):
    /// its `profile` id and its `appearance`, so its other open clients
    /// redraw in it (accounts.md#appearance).
    ProfileChanged,
    /// A play session `started`, `changed` (paused, played on, buffered,
    /// its device renamed or removed) or `ended` (its `session` id and `change`), for administrators who
    /// see it in Activity (web.md#activity): the owner sees every one;
    /// another administrator, members' accounts' and their own account's.
    /// Activity asks for its sessions again.
    ActivitySession,
    /// An administrator stopped one of the profile's play sessions (sent to
    /// that profile alone): its `session` id, who stopped it (`by`, their
    /// profile's name) and their `message`, plain text, or null. The player
    /// playing it stops and says so.
    PlaybackStopped,
    /// One of the profile's live sessions ended other than by its player
    /// (sent to that profile alone): its `session` id and `reason`
    /// (`taken_over`, with `by`, the profile's name who took it,
    /// `channel`, and `provider` and `provider_limit`, the provider whose
    /// connections were all in use and how many it has; `recording`, with
    /// `channel`; `offline`; `not_allowed`).
    /// The player stops and says why.
    LiveSessionEnded,
    /// A Live TV channel the profile cast stopped other than by its own
    /// doing (sent to that profile alone): its live `session`, the
    /// `device` (its id as a target of the device menu, and `device_name`), the `channel` (`id`, `name`,
    /// `number`) and `reason`: `taken_over` (with `by`, `by_you`,
    /// `taken_channel`, `taken_on`, the device, when it's by them, and
    /// `provider` and `provider_limit` when every connection of the
    /// provider was in use, not a move at the streams limit),
    /// `taken_back`, `off_air`, `lost` (turned off,
    /// another app took it, or nothing fetched), `stopped` (with
    /// `stopped_by` and `message`), `recording` (with `taken_channel`),
    /// `not_allowed`, or `change_failed` (with `changed_to`: the channel it
    /// changed to didn't start, and the device is stopped). The web client's remote says why.
    CastStopped,
    /// A recording started, ended or was deleted (to its profile and the
    /// administrators): its `recording` id and `state` (`recording`,
    /// `recorded`, `missed`, `failed`, `canceled`, `deleted`). Recordings
    /// and Activity ask for it again.
    RecordingChanged,
    /// The profile's schedule of recordings changed (to it and the
    /// administrators): a rule, the guide or a conflict moved something.
    /// The schedule is asked for again.
    ScheduleChanged,
    /// The seek previews of a file one of the profile's sessions plays were
    /// made (sent to that profile alone): its `session` id and `previews`,
    /// as the play answer gives them. The seek bar's preview has a picture
    /// from then on (playback.md#progress-and-markers).
    PreviewsReady,
    /// Some of the profile's converted downloads changed (sent to that
    /// profile, and to those that manage its account's downloads, who see
    /// them too): their ids, `downloads`. Asked for, converting, made,
    /// collected, removed or failed; the list is asked for again
    /// (playback.md#converted-downloads). With `progress`, only how far
    /// they've come (another percent converted, or fetched by their
    /// device): there's nothing for a device to check in for.
    ConversionChanged,
    /// Converted downloads in Activity's queue changed, for administrators
    /// who see their profile in Activity (web.md#activity), as
    /// `activity_session`: their ids, `downloads`. Activity asks for its
    /// queue again. With `progress`, as `conversion_changed`.
    ActivityDownloads,
    /// Rows on Home or a library's home changed, other than by their works
    /// changing (which `works_changed` tells): a collection on one of them
    /// changed (works added, taken out or moved, its title or rule, or it
    /// went), or the library's rows were arranged, for those who see its
    /// `library`; or Home's rows were arranged (or changes were too many to
    /// tell one by one), for everyone, without `library`. Home, and that library's home, are asked
    /// for again. At most one every ten seconds for each library, and for
    /// Home's rows (catalog.md#rows-and-changes).
    HomeChanged,
    /// A want changed (automation.md#the-api), to the profiles that asked
    /// for it and the administrators: its `want` id, `work`, `library` and
    /// `state` (`wanted`, `searching`, `downloading`, `importing`, `met`,
    /// `failed`), or `removed` when it went. Requests and the wanted list
    /// are asked for again.
    WantChanged,
}

impl EventType {
    fn name(self) -> &'static str {
        match self {
            Self::Reset => "reset",
            Self::ServerStopping => "server_stopping",
            Self::ConnectionHealth => "connection_health",
            Self::LibraryChanged => "library_changed",
            Self::WorksChanged => "works_changed",
            Self::BoxSetChanged => "box_set_changed",
            Self::ScanStarted => "scan_started",
            Self::ScanFinished => "scan_finished",
            Self::ScanQueued => "scan_queued",
            Self::Notification => "notification",
            Self::WorkChanged => "work_changed",
            Self::BackupsChanged => "backups_changed",
            Self::MovingInChanged => "moving_in_changed",
            Self::ProfileChanged => "profile_changed",
            Self::ActivitySession => "activity_session",
            Self::PlaybackStopped => "playback_stopped",
            Self::LiveSessionEnded => "live_session_ended",
            Self::CastStopped => "cast_stopped",
            Self::RecordingChanged => "recording_changed",
            Self::ScheduleChanged => "schedule_changed",
            Self::PreviewsReady => "previews_ready",
            Self::ConversionChanged => "conversion_changed",
            Self::ActivityDownloads => "activity_downloads",
            Self::HomeChanged => "home_changed",
            Self::WantChanged => "want_changed",
        }
    }
}

/// Who may see an event ([api.md](../../../specs/api.md#events)): a profile
/// sees only what's about what it may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Audience {
    Everyone,
    Administrators,
    Profile(Uuid),
    /// Those that see the library (accounts.md#limits).
    Library(Uuid),
    /// Those that see any of the libraries, or everyone when `everyone`
    /// (it's also about works in no library). Its `libraries` field holds
    /// only those the viewer sees ([`Kept::data_for`]).
    Libraries {
        libraries: Arc<[Uuid]>,
        everyone: bool,
    },
    /// Administrators who see a profile's sessions in Activity
    /// (accounts.md#sessions): of `account`, every administrator, unless
    /// it's `guarded`, an account holding an administrator, when only its
    /// own account and the owner's profile (the `Uuid`) see it.
    Activity {
        account: Uuid,
        guarded: Option<Uuid>,
    },
    /// A profile's recordings: the profile, and every administrator
    /// (live.md#recordings).
    Recording(Uuid),
    /// A want: the profiles that asked for it, and every administrator
    /// (automation.md#security).
    Wanted(Arc<[Uuid]>),
}

impl Audience {
    /// Whether `viewer` sees the event; `access` is what its limits let it
    /// see, read for an event about a library (`None`: no limits apply).
    pub fn includes(&self, viewer: &Viewer, access: Option<&catalog::Access>) -> bool {
        match *self {
            Self::Everyone => true,
            Self::Administrators => viewer.admin,
            Self::Profile(id) => viewer.profile == id,
            Self::Library(id) => viewer.admin || access.is_none_or(|a| a.sees_library(id)),
            Self::Libraries { ref libraries, everyone } => {
                everyone || viewer.admin || access.is_none_or(|a| libraries.iter().any(|l| a.sees_library(*l)))
            }
            Self::Recording(id) => viewer.admin || viewer.profile == id,
            Self::Wanted(ref profiles) => viewer.admin || profiles.contains(&viewer.profile),
            Self::Activity { account, guarded } => {
                viewer.admin && (viewer.account == account || guarded.is_none_or(|owner| viewer.profile == owner))
            }
        }
    }
}

/// An event to publish: its type, who sees it, and its data (a JSON
/// object, to which the hub adds `seq`).
#[derive(Debug, Clone)]
pub struct Event {
    kind: EventType,
    audience: Audience,
    data: Map<String, Value>,
    /// Fields of `data` only administrators get.
    admins_only: &'static [&'static str],
}

impl Event {
    pub fn new(kind: EventType, audience: Audience, data: Map<String, Value>) -> Self {
        Self { kind, audience, data, admins_only: &[] }
    }

    /// A scan's start or end: `scan_started` or `scan_finished`, with its
    /// library, and its location for administrators alone (locations are
    /// theirs to see), for those that see the library, as
    /// `library_changed` is. The hub numbers the scan.
    pub fn scan(change: &scan::ScanChange) -> Self {
        let mut data = Map::new();
        data.insert("library".to_owned(), Value::from(change.library.to_string()));
        data.insert("location".to_owned(), Value::from(change.location.to_string()));
        let kind = if change.running { EventType::ScanStarted } else { EventType::ScanFinished };
        Self { admins_only: &["location"], ..Self::new(kind, Audience::Library(change.library), data) }
    }

    /// A scan of `location` queued, out of the queue, or due as its wait
    /// ran out: `scan_queued`, with its library and whether one is
    /// `queued` now (null when the queue can't be read), and its location
    /// for administrators alone, for those that see the library.
    pub fn scan_queued(library: Uuid, location: Uuid, queued: Option<bool>) -> Self {
        let mut data = Map::new();
        data.insert("library".to_owned(), Value::from(library.to_string()));
        data.insert("location".to_owned(), Value::from(location.to_string()));
        data.insert("queued".to_owned(), queued.map_or(Value::Null, Value::from));
        Self { admins_only: &["location"], ..Self::new(EventType::ScanQueued, Audience::Library(library), data) }
    }

    /// A library added, changed or removed: `library_changed`, for those
    /// who see the library.
    pub fn library_changed(library: Uuid) -> Self {
        let mut data = Map::new();
        data.insert("library".to_owned(), Value::from(library.to_string()));
        Self::new(EventType::LibraryChanged, Audience::Library(library), data)
    }

    /// A library's folders, or the files in them, changed: a
    /// `library_changed` that says so (`files`), for what lists them.
    pub fn library_files_changed(library: Uuid) -> Self {
        let mut data = Map::new();
        data.insert("library".to_owned(), Value::from(library.to_string()));
        data.insert("files".to_owned(), Value::from(true));
        Self::new(EventType::LibraryChanged, Audience::Library(library), data)
    }

    /// Works changed (found or lost by a scan, matched, refreshed in their
    /// library's language, their pictures fetched, their files forgotten
    /// or removed): one `works_changed` naming every library they're in
    /// (`libraries`), for those who see any of them; for everyone when `elsewhere`, some are in no library.
    /// Each viewer is told only of the libraries it sees. None when
    /// there's nothing to tell.
    pub fn works_changed(libraries: &[Uuid], elsewhere: bool) -> Option<Self> {
        if libraries.is_empty() && !elsewhere {
            return None;
        }
        let mut data = Map::new();
        data.insert("libraries".to_owned(), libraries.iter().map(|l| Value::from(l.to_string())).collect());
        // As before `libraries`, for a client that reads only `library`;
        // one that finds neither refreshes every library's pages.
        if let [library] = libraries
            && !elsewhere
        {
            data.insert("library".to_owned(), Value::from(library.to_string()));
        }
        let audience = Audience::Libraries { libraries: libraries.into(), everyone: elsewhere };
        Some(Self::new(EventType::WorksChanged, audience, data))
    }

    /// Rows of Home or `library`'s home changed: `home_changed`, for those
    /// who see the library; without one, Home's rows were arranged (or
    /// changes were missed), for everyone. Sent through [`Hub::home_changed`], which keeps them apart.
    fn home_changed(library: Option<Uuid>) -> Self {
        match library {
            Some(library) => {
                let mut data = Map::new();
                data.insert("library".to_owned(), Value::from(library.to_string()));
                Self::new(EventType::HomeChanged, Audience::Library(library), data)
            }
            None => Self::new(EventType::HomeChanged, Audience::Everyone, Map::new()),
        }
    }

    /// A box set changed: `box_set_changed`, for everyone (a box set is
    /// the whole server's; its id tells nothing of what it holds).
    pub fn box_set_changed(box_set: Uuid) -> Self {
        let mut data = Map::new();
        data.insert("box_set".to_owned(), Value::from(box_set.to_string()));
        Self::new(EventType::BoxSetChanged, Audience::Everyone, data)
    }

    /// A change to a profile's data on works: a `work_changed` for each,
    /// to that profile alone.
    pub fn people(change: &catalog::PeopleChange) -> Vec<Self> {
        change
            .works_and_fields()
            .map(|(work, seq, fields)| {
                let mut data = Map::new();
                data.insert("work".to_owned(), Value::from(work.to_string()));
                data.insert("fields".to_owned(), fields.iter().map(|f| Value::from(f.as_str())).collect());
                data.insert("profile_seq".to_owned(), Value::from(seq));
                Self::new(EventType::WorkChanged, Audience::Profile(change.profile), data)
            })
            .collect()
    }

    /// A session's seek previews were made: `previews_ready`, to its
    /// profile alone.
    pub(crate) fn previews_ready(profile: Uuid, session: Uuid, previews: &crate::play::PreviewsAnswer) -> Self {
        let mut data = Map::new();
        data.insert("session".to_owned(), Value::from(session.to_string()));
        data.insert("previews".to_owned(), serde_json::to_value(previews).unwrap_or_default());
        Self::new(EventType::PreviewsReady, Audience::Profile(profile), data)
    }

    /// Some of a profile's converted downloads changed: `conversion_changed`,
    /// to `to`, that profile or one that manages its account's downloads.
    pub(crate) fn conversion_changed(changed: &playback::downloads::Changed, to: Uuid) -> Self {
        Self::downloads(EventType::ConversionChanged, Audience::Profile(to), changed)
    }

    /// The same change, for Activity's queue: `activity_downloads`, to the
    /// administrators who see the profile there (`account` and `guarded`
    /// as Activity's sessions).
    pub(crate) fn activity_downloads(changed: &playback::downloads::Changed, audience: Audience) -> Self {
        Self::downloads(EventType::ActivityDownloads, audience, changed)
    }

    /// An event of downloads that changed: their ids, `downloads`, and
    /// `progress` where only how far they've come did.
    fn downloads(kind: EventType, audience: Audience, changed: &playback::downloads::Changed) -> Self {
        let mut data = Map::new();
        let ids: Vec<Value> = changed.downloads.iter().map(|id| Value::from(id.to_string())).collect();
        data.insert("downloads".to_owned(), Value::from(ids));
        if changed.progress {
            data.insert("progress".to_owned(), Value::Bool(true));
        }
        Self::new(kind, audience, data)
    }

    /// A profile's appearance or picture changed: `profile_changed`, to
    /// that profile alone, with what changed as it is now (the whole
    /// appearance; the picture's address, or null without one).
    pub(crate) fn profile_changed(
        profile: Uuid,
        appearance: Option<crate::household::AppearanceView>,
        picture: Option<Option<String>>,
    ) -> Self {
        let mut data = Map::new();
        data.insert("profile".to_owned(), Value::from(profile.to_string()));
        if let Some(appearance) = appearance {
            data.insert("appearance".to_owned(), serde_json::to_value(appearance).unwrap_or_default());
        }
        if let Some(picture) = picture {
            data.insert("picture".to_owned(), picture.map_or(Value::Null, Value::from));
        }
        Self::new(EventType::ProfileChanged, Audience::Profile(profile), data)
    }

    /// A profile's own language, or the one it's shown in where Bosh isn't
    /// in its own, changed, or the server's, which it follows:
    /// `profile_changed` with `"languages": true`, to that profile alone,
    /// so its open clients ask who they are again and are shown in it
    /// (web.md#languages), and its remotes' sockets word what they send in
    /// it.
    pub(crate) fn languages_changed(profile: Uuid) -> Self {
        let mut data = Map::new();
        data.insert("profile".to_owned(), Value::from(profile.to_string()));
        data.insert("languages".to_owned(), Value::Bool(true));
        Self::new(EventType::ProfileChanged, Audience::Profile(profile), data)
    }

    /// What a profile's limits let it see changed (its own, or its main
    /// profile's): `profile_changed` with `"limits": true`, to that
    /// profile alone, so its open clients ask who they are again and keep
    /// nothing seen under the limits before (web.md#kept-screens).
    pub(crate) fn limits_changed(profile: Uuid) -> Self {
        let mut data = Map::new();
        data.insert("profile".to_owned(), Value::from(profile.to_string()));
        data.insert("limits".to_owned(), Value::Bool(true));
        Self::new(EventType::ProfileChanged, Audience::Profile(profile), data)
    }
}

/// An event as kept: its number, when, and its data written once for
/// every stream.
#[derive(Debug)]
struct Kept {
    seq: u64,
    at_ms: u128,
    kind: EventType,
    audience: Audience,
    data: String,
    /// Its data for those who aren't administrators, when some of it is
    /// theirs alone.
    others: Option<String>,
    /// Its data as an object, for an event about several libraries, whose
    /// `libraries` a profile with limits gets only those it sees of.
    object: Option<Map<String, Value>>,
}

impl Kept {
    fn new(seq: u64, at_ms: u128, event: &Event) -> Self {
        let mut data = event.data.clone();
        data.insert("seq".to_owned(), Value::from(seq));
        let others = (!event.admins_only.is_empty()).then(|| {
            let mut theirs = data.clone();
            for field in event.admins_only {
                theirs.remove(*field);
            }
            Value::Object(theirs).to_string()
        });
        // Only those who aren't administrators are told of fewer libraries:
        // without what's for administrators alone.
        let object = matches!(event.audience, Audience::Libraries { .. }).then(|| {
            let mut theirs = data.clone();
            for field in event.admins_only {
                theirs.remove(*field);
            }
            theirs
        });
        Self {
            seq,
            at_ms,
            kind: event.kind,
            audience: event.audience.clone(),
            data: Value::Object(data).to_string(),
            others,
            object,
        }
    }

    /// Its data as `viewer` gets it, under its limits' `access`: of
    /// several libraries, only those it sees are named.
    fn data_for(&self, viewer: &Viewer, access: Option<&catalog::Access>) -> String {
        if let (Audience::Libraries { libraries, .. }, Some(object), Some(access), false) =
            (&self.audience, &self.object, access, viewer.admin)
            && libraries.iter().any(|l| !access.sees_library(*l))
        {
            let mut object = object.clone();
            let seen = libraries.iter().filter(|l| access.sees_library(**l)).map(|l| Value::from(l.to_string()));
            object.insert("libraries".to_owned(), seen.collect());
            return Value::Object(object).to_string();
        }
        match &self.others {
            Some(others) if !viewer.admin => others.clone(),
            _ => self.data.clone(),
        }
    }
}

struct Ring {
    events: VecDeque<Arc<Kept>>,
    next: u64,
    /// The scans running, by their location: each one's `scan_started`,
    /// with its number as `scan`.
    scanning: HashMap<String, Event>,
}

impl Ring {
    /// The scans running, as `scan_started` events numbered `seq`, for a
    /// stream that starts afresh at `seq`.
    fn scanning(&self, seq: u64) -> Vec<Arc<Kept>> {
        let mut running: Vec<_> = self.scanning.iter().collect();
        // In a steady order, which tests rely on.
        running.sort_by(|a, b| a.0.cmp(b.0));
        running.into_iter().map(|(_, started)| Arc::new(Kept::new(seq, 0, started))).collect()
    }
}

/// The libraries' changes [`Hub::library_changes`] holds for a reader
/// that's behind.
const LIBRARY_CHANGES_HELD: usize = 256;

/// Where the server's parts publish events, and streams read them. Cheap to
/// clone.
#[derive(Clone)]
pub struct Hub {
    context: Context,
    ring: Arc<Mutex<Ring>>,
    latest: Arc<watch::Sender<u64>>,
    /// When `home_changed` was last sent, or is to be sent next, by library
    /// (`None`: Home's rows).
    homes: Arc<Mutex<HashMap<Option<Uuid>, Duration>>>,
    /// Works an administrator edited, told at most so often
    /// ([`Hub::works_edited`]).
    edits: Arc<Mutex<Edits>>,
    /// Each library that changed ([`Hub::library_changes`]), for other
    /// parts of the server to tell their own clients.
    libraries: broadcast::Sender<Uuid>,
    /// Sent as profiles' languages change ([`Event::languages_changed`]),
    /// for what words what it sends as it goes (a remote's socket): it
    /// chooses its language again.
    languages: Arc<watch::Sender<()>>,
}

/// How often `home_changed` is sent at most, for one library (or Home's
/// rows): an administrator arranging a collection sends several changes in
/// a row, and each would have every client ask for Home again.
pub const HOME_CHANGED_EVERY: Duration = Duration::from_secs(10);

/// How often edits to works' details, labels and pictures are told at most: a tool
/// that goes through a library edits one after another, and each telling
/// has every open page read its titles again.
pub const EDITS_TOLD_EVERY: Duration = Duration::from_secs(10);

/// Edited works' libraries, gathered to be told as one.
#[derive(Default)]
struct Edits {
    /// When some were last told; `None` before the first.
    told: Option<Duration>,
    /// The libraries to tell of next, and whether a work in none was edited
    /// too; `None` when nothing waits.
    waiting: Option<(BTreeSet<Uuid>, bool)>,
}

/// What a client missed since the number it gave.
enum Since {
    Events(Vec<Arc<Kept>>),
    /// More than is kept, or a number from a later stream: the last
    /// number, and the scans running.
    TooMuch {
        latest: u64,
        scanning: Vec<Arc<Kept>>,
    },
}

impl Hub {
    pub fn new(context: Context) -> Self {
        let now = unix_ms(&context);
        let first = u64::try_from(now).unwrap_or(u64::MAX / 1024).saturating_mul(1024).max(1);
        Self {
            context,
            ring: Arc::new(Mutex::new(Ring { events: VecDeque::new(), next: first, scanning: HashMap::new() })),
            latest: Arc::new(watch::Sender::new(first - 1)),
            homes: Arc::default(),
            edits: Arc::default(),
            libraries: broadcast::Sender::new(LIBRARY_CHANGES_HELD),
            languages: Arc::new(watch::Sender::new(())),
        }
    }

    /// Tells those who see `library` (everyone, for `None`: Home's rows)
    /// that Home's rows, and the library's home, changed: at once, unless
    /// one was sent less than [`HOME_CHANGED_EVERY`] ago, when one more is
    /// sent once that's passed, however many changes come meanwhile.
    pub fn home_changed(&self, library: Option<Uuid>) {
        // As the clock's time since the start: it only moves on.
        let now = self.context.clock().elapsed();
        let mut homes = self.homes.lock().unwrap_or_else(PoisonError::into_inner);
        let at = match homes.get(&library) {
            // One is to be sent already, and tells of this too.
            Some(next) if *next > now => return,
            Some(last) if *last + HOME_CHANGED_EVERY > now => *last + HOME_CHANGED_EVERY,
            _ => now,
        };
        homes.insert(library, at);
        drop(homes);
        if at == now {
            self.publish(Event::home_changed(library));
        } else {
            let hub = self.clone();
            tokio::spawn(async move {
                tokio::time::sleep(at - now).await;
                // Sent now, by the clock, which may not have reached `at`;
                // unless another is waiting already, to be sent after this.
                let sent = hub.context.clock().elapsed();
                let mut homes = hub.homes.lock().unwrap_or_else(PoisonError::into_inner);
                if homes.get(&library) == Some(&at) {
                    homes.insert(library, sent);
                }
                drop(homes);
                hub.publish(Event::home_changed(library));
            });
        }
    }

    /// Tells what words as it goes that the server's language changed,
    /// which a profile's words may fall back to though it has a language
    /// of its own (one Bosh isn't in).
    pub(crate) fn server_language_changed(&self) {
        self.languages.send_replace(());
    }

    /// Told of changes to profiles' languages, and the server's.
    pub(crate) fn languages_changes(&self) -> watch::Receiver<()> {
        self.languages.subscribe()
    }

    /// Publishes an event to every stream whose viewer it's for, and keeps
    /// it for those that reconnect. Returns its number.
    pub fn publish(&self, mut event: Event) -> u64 {
        let now = unix_ms(&self.context);
        let mut ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        let seq = ring.next;
        ring.next += 1;
        let location = |data: &Map<String, Value>| {
            data.get("location").or_else(|| data.get("library")).map(Value::to_string).unwrap_or_default()
        };
        match event.kind {
            // A scan's number is its start's.
            EventType::ScanStarted => {
                event.data.insert("scan".to_owned(), Value::from(seq));
                ring.scanning.insert(location(&event.data), event.clone());
            }
            EventType::ScanFinished => {
                let scan = ring.scanning.remove(&location(&event.data)).and_then(|s| s.data.get("scan").cloned());
                event.data.insert("scan".to_owned(), scan.unwrap_or(Value::from(seq)));
            }
            _ => {}
        }
        ring.events.push_back(Arc::new(Kept::new(seq, now, &event)));
        let kept_for = KEPT_FOR.as_millis();
        while ring.events.len() > KEPT_AT_MOST
            || ring.events.front().is_some_and(|e| now.saturating_sub(e.at_ms) > kept_for)
        {
            ring.events.pop_front();
        }
        drop(ring);
        if event.kind == EventType::ProfileChanged && event.data.get("languages") == Some(&Value::Bool(true)) {
            self.languages.send_replace(());
        }
        self.latest.send_replace(seq);
        if let (EventType::LibraryChanged, Audience::Library(library)) = (event.kind, &event.audience) {
            let _ = self.libraries.send(*library);
        }
        seq
    }

    /// Tells of a work in `libraries` (none: in no library) whose details,
    /// labels or pictures an administrator edited, as [`Hub::works_settled`] does:
    /// at once, unless one was told less than [`EDITS_TOLD_EVERY`] ago, when
    /// all that are edited until that's passed are told as one.
    pub(crate) fn works_edited(&self, libraries: &[Uuid]) {
        let now = self.context.clock().elapsed();
        let mut edits = self.edits.lock().unwrap_or_else(PoisonError::into_inner);
        let next = edits.told.map_or(now, |told| told + EDITS_TOLD_EVERY);
        if let Some((others, elsewhere)) = &mut edits.waiting {
            others.extend(libraries);
            *elsewhere |= libraries.is_empty();
            return;
        }
        if next <= now {
            edits.told = Some(now);
            drop(edits);
            return self.works_settled(libraries);
        }
        edits.waiting = Some((libraries.iter().copied().collect(), libraries.is_empty()));
        drop(edits);
        let hub = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(next - now).await;
            let mut edits = hub.edits.lock().unwrap_or_else(PoisonError::into_inner);
            edits.told = Some(hub.context.clock().elapsed());
            let waiting = edits.waiting.take();
            drop(edits);
            if let Some((libraries, elsewhere)) = waiting {
                hub.tell_works(&Vec::from_iter(libraries), elsewhere);
            }
        });
    }

    /// Tells of works matched by hand, or made the owner's own, in
    /// `libraries` (none: in no library): one `works_changed`, and other
    /// parts of the server of each library, as a `library_changed` would.
    pub(crate) fn works_settled(&self, libraries: &[Uuid]) {
        self.tell_works(libraries, libraries.is_empty());
    }

    fn tell_works(&self, libraries: &[Uuid], elsewhere: bool) {
        if let Some(event) = Event::works_changed(libraries, elsewhere) {
            self.publish(event);
        }
        for library in libraries {
            let _ = self.libraries.send(*library);
        }
    }

    /// The libraries whose changes other parts of the server tell their own
    /// clients of, from now on: one `library_changed` is published for
    /// (added, changed or removed, or its collections changed), or with
    /// works matched or edited by hand ([`Hub::works_settled`]).
    pub fn library_changes(&self) -> broadcast::Receiver<Uuid> {
        self.libraries.subscribe()
    }

    /// The last event's number (or the one before the first, before any).
    pub fn latest(&self) -> u64 {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner).next - 1
    }

    /// The last event's number, and the scans running then, as a stream
    /// that starts afresh begins with them.
    fn start(&self) -> (u64, Vec<Arc<Kept>>) {
        let ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        let latest = ring.next - 1;
        (latest, ring.scanning(latest))
    }

    fn since(&self, last: u64) -> Since {
        let ring = self.ring.lock().unwrap_or_else(PoisonError::into_inner);
        let latest = ring.next - 1;
        if last == latest {
            return Since::Events(Vec::new());
        }
        let too_much = || Since::TooMuch { latest, scanning: ring.scanning(latest) };
        if last > latest {
            return too_much();
        }
        // Numbers are kept in order with no gaps, so the first missed is at
        // a known place, if it's still kept.
        match ring.events.front() {
            Some(front) if front.seq <= last + 1 => {
                let skip = usize::try_from(last + 1 - front.seq).unwrap_or(usize::MAX);
                Since::Events(ring.events.iter().skip(skip).cloned().collect())
            }
            _ => too_much(),
        }
    }
}

fn unix_ms(context: &Context) -> u128 {
    context.clock().now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EventsQuery {
    /// The last event's `id` the client saw, to get what it missed; the
    /// `Last-Event-ID` header does the same, and this wins.
    after: Option<u64>,
}

/// The signed-in client's events, as server-sent events.
///
/// Each event's `id` is its number: a client that reconnects sends the last
/// one as `Last-Event-ID` (or `after`) and gets what it missed, or `reset`
/// when that's more than the server keeps (at least an hour). A comment
/// line comes every 30 seconds. The stream ends when the server stops,
/// after `server_stopping`; and, with no event, within 30 seconds of its
/// sign-in ending or changing (signed out, the profile switched or
/// deleted, the role changed): the client asks who is signed in again.
#[utoipa::path(
    get,
    path = "/events",
    operation_id = "get_events",
    tag = "events",
    params(
        EventsQuery,
        ("Last-Event-ID" = Option<u64>, Header, description = "The last event's `id` the client saw"),
        ("for_profile" = Option<Uuid>, Query, description = "The profile it's asked as: `profile_switched` when the session is on another (api.md#the-profile-a-request-is-for)"),
    ),
    responses(
        (status = 200, description = "The stream; each event's `event` is one of `EventType`", content_type = "text/event-stream", body = String),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 409, description = "The session is on another profile than `for_profile` (`profile_switched`)", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn stream(
    State(state): State<AppState>,
    query: Result<Query<EventsQuery>, QueryRejection>,
    headers: HeaderMap,
) -> Response {
    // Told from before it's checked: a sign-in ending meanwhile isn't missed.
    let ended = state.accounts.sign_ins_ended();
    // Who's asking comes first, so a stranger learns nothing from the query.
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    let Ok(Query(query)) = query else {
        return ApiError::new(ErrorCode::BadRequest, "events.badAfter").into_response();
    };
    let after = query.after.or_else(|| {
        let header = headers.get("last-event-id")?;
        // An id the server can't read can't say what was missed: it's
        // taken as one the server hasn't reached, which sends `reset`.
        Some(header.to_str().ok().and_then(|v| v.trim().parse().ok()).unwrap_or(u64::MAX))
    });
    let sign_in = SignIn {
        auth: state.auth.clone(),
        headers: headers.clone(),
        context: state.context.clone(),
        unchecked: Unchecked::default(),
        ended,
    };
    let events = events_within(
        state.hub.clone(),
        viewer,
        Some(state.seer.clone()),
        after,
        state.stopping.subscribe(),
        Some(sign_in),
    );
    let mut response = Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)).into_response();
    // nginx buffers answers unless told not to, which holds events back.
    response.headers_mut().insert("x-accel-buffering", axum::http::HeaderValue::from_static("no"));
    response
}

struct Reader {
    hub: Hub,
    viewer: Viewer,
    /// The viewer's limits, read again for each batch with an event about
    /// a library, so a change applies at once.
    seer: Option<limits::Seer>,
    last: u64,
    pending: VecDeque<SseEvent>,
    latest: watch::Receiver<u64>,
    stopping: watch::Receiver<bool>,
    /// Whether this stream has sent `server_stopping`.
    told_stopping: bool,
    /// Checked every [`CHECK_EVERY`], and as sign-ins end; none in tests
    /// that don't.
    sign_in: Option<SignIn>,
    check: tokio::time::Interval,
}

impl Reader {
    /// What the viewer's limits let it see, when `events` has one about a
    /// library and limits may apply; with them unreadable, no library.
    async fn access(&self, events: &[Arc<Kept>]) -> Option<catalog::Access> {
        let seer = self.seer.as_ref()?;
        if self.viewer.admin
            || !events.iter().any(|e| matches!(e.audience, Audience::Library(_) | Audience::Libraries { .. }))
        {
            return None;
        }
        Some(match seer.effective(self.viewer.profile, self.viewer.admin).await {
            Ok(effective) => effective.access,
            Err(err) => {
                tracing::warn!("the events stream can't read a profile's limits: {err}");
                catalog::Access::nothing()
            }
        })
    }

    async fn push_seen(&mut self, events: Vec<Arc<Kept>>) {
        let access = self.access(&events).await;
        for e in events {
            if e.audience.includes(&self.viewer, access.as_ref()) {
                self.pending.push_back(sse(e.seq, e.kind, e.data_for(&self.viewer, access.as_ref())));
            }
        }
    }
}

/// The events for `viewer` after `after` (or from now), until the server
/// stops, with no limits.
#[cfg(test)]
fn events(
    hub: Hub,
    viewer: Viewer,
    after: Option<u64>,
    stopping: watch::Receiver<bool>,
    sign_in: Option<SignIn>,
) -> impl Stream<Item = Result<SseEvent, Infallible>> + Send + 'static {
    events_within(hub, viewer, None, after, stopping, sign_in)
}

/// The events for `viewer` after `after` (or from now), until the server
/// stops; those about a library only if its limits (from `seer`) let it
/// see the library.
fn events_within(
    hub: Hub,
    viewer: Viewer,
    seer: Option<limits::Seer>,
    after: Option<u64>,
    stopping: watch::Receiver<bool>,
    sign_in: Option<SignIn>,
) -> impl Stream<Item = Result<SseEvent, Infallible>> + Send + 'static {
    // Subscribed before the first read, so nothing published between the
    // two is missed.
    let latest = hub.latest.subscribe();
    let (last, scanning) = match after {
        Some(after) => (after, Vec::new()),
        None => hub.start(),
    };
    // Its first tick is at once: a check as the stream starts waiting.
    let mut check = tokio::time::interval(CHECK_EVERY);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let pending = VecDeque::new();
    let reader = Reader { hub, viewer, seer, last, pending, latest, stopping, told_stopping: false, sign_in, check };
    futures_util::stream::unfold((reader, Some(scanning)), |(mut r, mut first)| async move {
        if let Some(scanning) = first.take() {
            r.push_seen(scanning).await;
        }
        loop {
            // Checked when due even while events keep coming, so a busy
            // stream ends as soon as an idle one.
            if let Some(sign_in) = &mut r.sign_in
                && sign_in.due(&mut r.check).now_or_never().is_some()
                && !sign_in.holds(&r.viewer).await
            {
                return None;
            }
            if let Some(event) = r.pending.pop_front() {
                return Some((Ok(event), (r, None)));
            }
            match r.hub.since(r.last) {
                Since::Events(events) => {
                    let access = r.access(&events).await;
                    for e in events {
                        r.last = e.seq;
                        if e.audience.includes(&r.viewer, access.as_ref()) {
                            r.told_stopping |= e.kind == EventType::ServerStopping;
                            r.pending.push_back(sse(e.seq, e.kind, e.data_for(&r.viewer, access.as_ref())));
                        }
                    }
                }
                Since::TooMuch { latest, scanning } => {
                    r.last = latest;
                    r.pending.push_back(sse(r.last, EventType::Reset, format!("{{\"seq\":{}}}", r.last)));
                    r.push_seen(scanning).await;
                }
            }
            if !r.pending.is_empty() {
                continue;
            }
            if *r.stopping.borrow() {
                // A stream that began just as the server stopped starts
                // after the stop's event: it's told all the same.
                if r.told_stopping {
                    return None;
                }
                r.told_stopping = true;
                r.pending.push_back(sse(r.last, EventType::ServerStopping, format!("{{\"seq\":{}}}", r.last)));
                continue;
            }
            tokio::select! {
                changed = r.latest.changed() => if changed.is_err() { return None },
                changed = r.stopping.changed() => if changed.is_err() { return None },
                () = async {
                    match &mut r.sign_in {
                        Some(sign_in) => sign_in.due(&mut r.check).await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Some(sign_in) = &mut r.sign_in && !sign_in.holds(&r.viewer).await {
                        return None;
                    }
                }
            }
        }
    })
}

fn sse(seq: u64, kind: EventType, data: String) -> SseEvent {
    SseEvent::default().id(seq.to_string()).event(kind.name()).data(data)
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use context::{ManualClock, SeededRandom};
    use futures_util::StreamExt;

    use super::*;

    fn hub() -> (Arc<ManualClock>, Hub) {
        let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
        let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(1)));
        (clock, Hub::new(context))
    }

    fn stopping() -> (watch::Sender<bool>, watch::Receiver<bool>) {
        watch::channel(false)
    }

    fn viewer(admin: bool) -> Viewer {
        Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin }
    }

    fn event(audience: Audience) -> Event {
        Event::new(EventType::ServerStopping, audience, Map::new())
    }

    #[test]
    fn a_librarys_changes_are_told_to_other_parts() {
        let (_clock, hub) = hub();
        let mut changes = hub.library_changes();
        let library = Uuid::from_u128(7);
        hub.publish(event(Audience::Library(library)));
        hub.publish(Event::library_changed(library));
        assert_eq!(changes.try_recv().ok(), Some(library));
        assert!(changes.try_recv().is_err(), "only library_changed");

        // Works matched by hand: one event for the pages, and each library for the others.
        let other = Uuid::from_u128(8);
        let before = hub.latest();
        hub.works_settled(&[library, other]);
        assert_eq!(hub.latest(), before + 1, "one event, however many libraries");
        assert_eq!((changes.try_recv().ok(), changes.try_recv().ok()), (Some(library), Some(other)));
        hub.works_settled(&[]);
        assert_eq!(hub.latest(), before + 2, "a work in no library is told of too");
        assert!(changes.try_recv().is_err());
    }

    fn seqs(events: Since) -> Option<Vec<u64>> {
        match events {
            Since::Events(events) => Some(events.iter().map(|e| e.seq).collect()),
            Since::TooMuch { .. } => None,
        }
    }

    #[test]
    fn a_change_of_languages_is_told_to_what_words_as_it_goes() {
        let (_, hub) = hub();
        let mut languages = hub.languages_changes();
        hub.publish(Event::profile_changed(Uuid::from_u128(1), None, Some(None)));
        hub.publish(Event::limits_changed(Uuid::from_u128(1)));
        assert!(!languages.has_changed().unwrap(), "nothing of languages");
        hub.publish(Event::languages_changed(Uuid::from_u128(1)));
        assert!(languages.has_changed().unwrap());
        languages.borrow_and_update();
        assert!(!languages.has_changed().unwrap());
    }

    #[test]
    fn numbers_start_from_the_clock_and_rise_across_restarts() {
        let (clock, first) = hub();
        let a = first.publish(event(Audience::Everyone));
        assert_eq!(a, 1_795_000_000_000 * 1024);
        assert_eq!(first.publish(event(Audience::Everyone)), a + 1);
        clock.advance(Duration::from_millis(1));
        let restarted = Hub::new(Context::new(clock, Arc::new(SeededRandom::new(1))));
        assert!(restarted.publish(event(Audience::Everyone)) > a + 1);
        assert!(matches!(restarted.since(a + 1), Since::TooMuch { .. }), "a number from before the restart");
    }

    #[test]
    fn what_was_missed_comes_from_what_is_kept() {
        let (clock, hub) = hub();
        let before = hub.latest();
        let a = hub.publish(event(Audience::Everyone));
        let b = hub.publish(event(Audience::Everyone));
        assert_eq!(seqs(hub.since(before)), Some(vec![a, b]));
        assert_eq!(seqs(hub.since(a)), Some(vec![b]));
        assert_eq!(seqs(hub.since(b)), Some(vec![]));
        assert_eq!(seqs(hub.since(b + 1)), None, "a number the server hasn't reached");

        // An hour on, the next event pushes out those older than an hour.
        clock.advance(KEPT_FOR + Duration::from_millis(1));
        let c = hub.publish(event(Audience::Everyone));
        assert_eq!(seqs(hub.since(b)), Some(vec![c]), "what's kept still follows on from b");
        assert_eq!(seqs(hub.since(a)), None, "b is gone, so a's reader missed too much");
    }

    #[tokio::test(start_paused = true)]
    async fn home_changed_is_sent_at_most_once_every_ten_seconds_for_each_library() {
        let (clock, hub) = hub();
        let library = Uuid::from_u128(7);
        let sent = |since: u64| match hub.since(since) {
            Since::Events(events) => events
                .iter()
                .map(|e| {
                    assert_eq!(e.kind, EventType::HomeChanged);
                    e.audience.clone()
                })
                .collect::<Vec<_>>(),
            Since::TooMuch { .. } => panic!("all kept"),
        };
        let before = hub.latest();
        hub.home_changed(Some(library));
        hub.home_changed(None);
        assert_eq!(sent(before), [Audience::Library(library), Audience::Everyone], "the first of each at once");

        // Those within ten seconds, as one, once they've passed.
        let first = hub.latest();
        clock.advance(Duration::from_secs(4));
        hub.home_changed(Some(library));
        clock.advance(Duration::from_secs(1));
        hub.home_changed(Some(library));
        tokio::time::sleep(Duration::from_secs(6) - Duration::from_millis(1)).await;
        assert_eq!(sent(first), []);
        tokio::time::sleep(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(sent(first), [Audience::Library(library)]);
        let after = hub.latest();
        clock.advance(HOME_CHANGED_EVERY);
        tokio::time::sleep(HOME_CHANGED_EVERY * 2).await;
        assert_eq!(sent(after), [], "and nothing more after it");

        // Ten seconds after that one, the next is sent at once.
        let second = hub.latest();
        hub.home_changed(Some(library));
        assert_eq!(sent(second), [Audience::Library(library)]);
    }

    #[tokio::test(start_paused = true)]
    async fn many_edits_are_told_at_most_once_every_ten_seconds() {
        let (clock, hub) = hub();
        let (a, b) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let sent = |since: u64| match hub.since(since) {
            Since::Events(events) => events.iter().map(|e| e.audience.clone()).collect::<Vec<_>>(),
            Since::TooMuch { .. } => panic!("all kept"),
        };
        let told = |libraries: &[Uuid], everyone| Audience::Libraries { libraries: libraries.into(), everyone };
        let mut others = hub.library_changes();
        let before = hub.latest();
        hub.works_edited(&[a]);
        assert_eq!(sent(before), [told(&[a], false)], "the first at once");

        // A tool edits on: one more, naming every library, once ten seconds have passed.
        let first = hub.latest();
        for _ in 0..200 {
            hub.works_edited(&[b]);
            hub.works_edited(&[a]);
        }
        hub.works_edited(&[]);
        tokio::time::sleep(EDITS_TOLD_EVERY - Duration::from_millis(1)).await;
        assert_eq!(sent(first), []);
        clock.advance(EDITS_TOLD_EVERY);
        tokio::time::sleep(Duration::from_millis(1)).await;
        tokio::task::yield_now().await;
        assert_eq!(sent(first), [told(&[a, b], true)]);
        let heard: Vec<_> = std::iter::from_fn(|| others.try_recv().ok()).collect();
        assert_eq!(heard, [a, a, b], "Jellyfin apps with them");

        // And the next after another ten seconds at once.
        let second = hub.latest();
        clock.advance(EDITS_TOLD_EVERY);
        tokio::time::sleep(EDITS_TOLD_EVERY * 2).await;
        assert_eq!(sent(second), [], "nothing more after it");
        hub.works_edited(&[b]);
        assert_eq!(sent(second), [told(&[b], false)]);
    }

    #[test]
    fn a_clock_put_back_keeps_events() {
        let (clock, hub) = hub();
        let a = hub.publish(event(Audience::Everyone));
        clock.set(SystemTime::UNIX_EPOCH);
        hub.publish(event(Audience::Everyone));
        assert_eq!(seqs(hub.since(a - 1)).map(|s| s.len()), Some(2));
    }

    #[test]
    fn audiences() {
        let (sam, alex) = (viewer(true), Viewer { profile: Uuid::from_u128(3), ..viewer(false) });
        assert!(Audience::Everyone.includes(&alex, None));
        assert!(Audience::Administrators.includes(&sam, None) && !Audience::Administrators.includes(&alex, None));
        assert!(
            Audience::Profile(sam.profile).includes(&sam, None)
                && !Audience::Profile(sam.profile).includes(&alex, None)
        );
        let kids = Uuid::from_u128(7);
        let only_kids = catalog::Access::new(Some(vec![kids]), Vec::new());
        let none = catalog::Access::nothing();
        assert!(Audience::Library(kids).includes(&alex, Some(&only_kids)));
        assert!(!Audience::Library(kids).includes(&alex, Some(&none)), "a library a profile doesn't see");
        assert!(Audience::Library(kids).includes(&sam, Some(&none)), "an administrator sees every library");
        // Activity: a member's account's sessions to every administrator;
        // an administrator's account's to its own and the owner's alone.
        let member = Audience::Activity { account: Uuid::from_u128(9), guarded: None };
        assert!(member.includes(&sam, None) && !member.includes(&alex, None), "administrators only");
        let owner = Uuid::from_u128(8);
        let jordans = Audience::Activity { account: Uuid::from_u128(7), guarded: Some(owner) };
        assert!(!jordans.includes(&sam, None), "another administrator's account");
        assert!(jordans.includes(&Viewer { profile: owner, ..sam }, None), "the owner sees it");
        assert!(jordans.includes(&Viewer { account: Uuid::from_u128(7), ..sam }, None), "its own account");
    }

    #[test]
    fn works_changed_in_several_libraries_names_only_those_seen() {
        let (sam, alex) = (viewer(true), Viewer { profile: Uuid::from_u128(3), ..viewer(false) });
        let (kids, films) = (Uuid::from_u128(7), Uuid::from_u128(8));
        let only_kids = catalog::Access::new(Some(vec![kids]), Vec::new());
        let none = catalog::Access::nothing();
        assert!(Event::works_changed(&[], false).is_none(), "nothing to tell");

        let both = Event::works_changed(&[kids, films], false).unwrap();
        assert!(both.audience.includes(&alex, Some(&only_kids)), "one of them is seen");
        assert!(!both.audience.includes(&alex, Some(&none)), "neither is");
        assert!(both.audience.includes(&sam, Some(&none)), "an administrator sees every library");
        let kept = Kept::new(5, 0, &both);
        let libraries = |data: String| serde_json::from_str::<Value>(&data).unwrap()["libraries"].clone();
        assert_eq!(libraries(kept.data_for(&alex, Some(&only_kids))), serde_json::json!([kids.to_string()]));
        assert_eq!(
            libraries(kept.data_for(&sam, None)),
            serde_json::json!([kids.to_string(), films.to_string()]),
            "administrators are told of both"
        );
        assert_eq!(
            libraries(kept.data_for(&alex, None)),
            serde_json::json!([kids.to_string(), films.to_string()]),
            "no limits"
        );

        assert!(!kept.data.contains("\"library\""), "two libraries: no `library`");
        let one = Kept::new(7, 0, &Event::works_changed(&[kids], false).unwrap());
        assert!(one.data.contains(&format!("\"library\":\"{kids}\"")), "one library, as before: {}", one.data);

        // Of works in no library too: everyone's, naming what each sees.
        let elsewhere = Event::works_changed(&[films], true).unwrap();
        assert!(elsewhere.audience.includes(&alex, Some(&none)));
        let kept = Kept::new(6, 0, &elsewhere);
        assert_eq!(libraries(kept.data_for(&alex, Some(&only_kids))), serde_json::json!([]));
        assert!(kept.data_for(&alex, Some(&only_kids)).contains("\"seq\":6"));
        assert!(!kept.data.contains("\"library\""), "not only its library's works changed");
    }

    async fn next(stream: &mut (impl Stream<Item = Result<SseEvent, Infallible>> + Unpin)) -> Option<String> {
        let event = tokio::time::timeout(Duration::from_secs(5), stream.next()).await.ok()??;
        let Ok(event) = event;
        Some(format!("{event:?}"))
    }

    #[tokio::test]
    async fn a_stream_sends_what_its_viewer_may_see_then_ends_when_the_server_stops() {
        let (_clock, hub) = hub();
        let (stop, stopping) = stopping();
        let mut stream = Box::pin(events(hub.clone(), viewer(false), None, stopping, None));
        hub.publish(event(Audience::Administrators));
        let mine = hub.publish(event(Audience::Profile(viewer(false).profile)));
        let sent = next(&mut stream).await.unwrap_or_default();
        assert!(sent.contains(&mine.to_string()), "{sent}");

        let last = hub.publish(event(Audience::Everyone));
        stop.send_replace(true);
        let sent = next(&mut stream).await.unwrap_or_default();
        assert!(sent.contains(&last.to_string()), "what was published before the stop still goes: {sent}");
        assert!(next(&mut stream).await.is_none(), "then the stream ends");
    }

    /// A sign-in that holds until it's ended.
    struct Ending(Arc<Mutex<Option<Viewer>>>);

    impl Auth for Ending {
        fn viewer<'a>(
            &'a self,
            _: &'a HeaderMap,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Viewer>> + Send + 'a>> {
            Box::pin(std::future::ready(*self.0.lock().unwrap_or_else(PoisonError::into_inner)))
        }
    }

    fn sign_in(auth: Arc<dyn Auth>, clock: Arc<ManualClock>) -> SignIn {
        let context = Context::new(clock, Arc::new(SeededRandom::new(2)));
        let ended = watch::channel(()).1;
        SignIn { auth, headers: HeaderMap::new(), context, unchecked: Unchecked::default(), ended }
    }

    /// A sign-in that can't be checked.
    struct Unsure;

    impl Auth for Unsure {
        fn viewer<'a>(
            &'a self,
            _: &'a HeaderMap,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Viewer>> + Send + 'a>> {
            Box::pin(std::future::ready(None))
        }

        fn check<'a>(
            &'a self,
            _: &'a HeaderMap,
            _: bool,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<Viewer>, ()>> + Send + 'a>> {
            Box::pin(std::future::ready(Err(())))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_whose_sign_in_cant_be_checked_for_long_ends() {
        let (clock, hub) = hub();
        let (_stop, stopping) = stopping();
        let sign_in = sign_in(Arc::new(Unsure), clock.clone());
        let mut stream = Box::pin(events(hub.clone(), viewer(true), None, stopping, Some(sign_in)));
        let first = hub.publish(event(Audience::Administrators));
        assert!(next(&mut stream).await.unwrap_or_default().contains(&first.to_string()), "a hitch keeps it");

        clock.advance(crate::auth::UNCHECKED_AT_MOST);
        tokio::time::advance(CHECK_EVERY).await;
        hub.publish(event(Audience::Everyone));
        assert!(next(&mut stream).await.is_none(), "unchecked that long, it ends");
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_ends_once_its_sign_in_no_longer_holds() {
        let (clock, hub) = hub();
        let (_stop, stopping) = stopping();
        let now = Arc::new(Mutex::new(Some(viewer(true))));
        let sign_in = sign_in(Arc::new(Ending(now.clone())), clock);
        let mut stream = Box::pin(events(hub.clone(), viewer(true), None, stopping, Some(sign_in)));
        let first = hub.publish(event(Audience::Administrators));
        assert!(next(&mut stream).await.unwrap_or_default().contains(&first.to_string()));

        // Still an administrator's after a check: it carries on.
        tokio::time::advance(CHECK_EVERY + Duration::from_secs(1)).await;
        let second = hub.publish(event(Audience::Administrators));
        assert!(next(&mut stream).await.unwrap_or_default().contains(&second.to_string()));

        // Made a member: the next check ends it, even with events waiting.
        *now.lock().unwrap_or_else(PoisonError::into_inner) = Some(viewer(false));
        tokio::time::advance(CHECK_EVERY).await;
        hub.publish(event(Audience::Everyone));
        assert!(next(&mut stream).await.is_none(), "it ends within a check");
    }

    #[tokio::test(start_paused = true)]
    async fn a_stream_ends_as_its_sign_in_does() {
        let (clock, hub) = hub();
        let (_stop, stopping) = stopping();
        let now = Arc::new(Mutex::new(Some(viewer(true))));
        let (tell, ended) = watch::channel(());
        let sign_in = SignIn { ended, ..sign_in(Arc::new(Ending(now.clone())), clock) };
        let mut stream = Box::pin(events(hub.clone(), viewer(true), None, stopping, Some(sign_in)));
        let first = hub.publish(event(Audience::Everyone));
        assert!(next(&mut stream).await.unwrap_or_default().contains(&first.to_string()));

        // Another's sign-in ended: it carries on, waiting and told of more.
        tell.send_replace(());
        assert!(next(&mut stream).now_or_never().is_none());
        let second = hub.publish(event(Audience::Everyone));
        assert!(next(&mut stream).await.unwrap_or_default().contains(&second.to_string()));

        // Its own: at once, with no check due.
        *now.lock().unwrap_or_else(PoisonError::into_inner) = None;
        tell.send_replace(());
        assert_eq!(next(&mut stream).now_or_never(), Some(None), "it ends at once");
    }

    #[tokio::test]
    async fn a_stream_that_starts_after_the_stop_is_still_told() {
        let (_clock, hub) = hub();
        let (stop, stopping) = stopping();
        hub.publish(event(Audience::Everyone));
        stop.send_replace(true);
        let mut late = Box::pin(events(hub.clone(), viewer(false), None, stopping, None));
        let sent = next(&mut late).await.unwrap_or_default();
        assert!(sent.contains("server_stopping"), "{sent}");
        assert!(next(&mut late).await.is_none());
    }

    fn scan(location: u128, running: bool) -> Event {
        Event::scan(&scan::ScanChange {
            library: Uuid::from_u128(7),
            location: Uuid::from_u128(location),
            running,
            nfos_told: false,
            titles: Vec::new(),
        })
    }

    #[tokio::test]
    async fn a_scan_is_told_by_its_number_and_its_location_only_to_administrators() {
        let (_clock, hub) = hub();
        let (_stop, stopping) = stopping();
        let mut member = Box::pin(events(hub.clone(), viewer(false), None, stopping.clone(), None));
        let mut admin = Box::pin(events(hub.clone(), viewer(true), None, stopping, None));
        let location = Uuid::from_u128(1).to_string();
        let started = hub.publish(scan(1, true));
        hub.publish(scan(1, false));
        for (stream, sees) in [(&mut member, false), (&mut admin, true)] {
            for kind in ["scan_started", "scan_finished"] {
                let sent = next(stream).await.unwrap_or_default();
                assert!(sent.contains(&format!("event: {kind}")), "{sent}");
                assert!(sent.contains(&format!("\\\"scan\\\":{started}")), "both carry the start's number: {sent}");
                assert!(sent.contains(&Uuid::from_u128(7).to_string()), "and the library: {sent}");
                assert_eq!(sent.contains(&location), sees, "the location goes to administrators alone: {sent}");
            }
        }
    }

    #[tokio::test]
    async fn a_stream_that_starts_afresh_begins_with_the_scans_running() {
        let (_clock, hub) = hub();
        hub.publish(scan(1, true));
        let second = hub.publish(scan(2, true));
        hub.publish(scan(1, false));
        let latest = hub.latest();
        let (_stop, stopping) = stopping();
        let mut fresh = Box::pin(events(hub.clone(), viewer(true), None, stopping.clone(), None));
        let sent = next(&mut fresh).await.unwrap_or_default();
        assert!(sent.contains("event: scan_started") && sent.contains(&format!("id: {latest}")), "{sent}");
        assert!(
            sent.contains(&Uuid::from_u128(2).to_string()) && sent.contains(&format!("\\\"seq\\\":{latest}")),
            "{sent}"
        );
        assert!(sent.contains(&format!("\\\"scan\\\":{second}")), "numbered as its own start: {sent}");
        // A member's begins with it too, without its location.
        let mut member = Box::pin(events(hub.clone(), viewer(false), None, stopping.clone(), None));
        let sent = next(&mut member).await.unwrap_or_default();
        assert!(sent.contains("event: scan_started") && sent.contains(&format!("\\\"scan\\\":{second}")), "{sent}");
        assert!(!sent.contains(&Uuid::from_u128(2).to_string()), "{sent}");
        // Then what comes next, and nothing about the scan that ended.
        let after = hub.publish(scan(2, false));
        let sent = next(&mut fresh).await.unwrap_or_default();
        assert!(sent.contains("event: scan_finished") && sent.contains(&format!("id: {after}")), "{sent}");

        // A client that reconnects in time gets what it missed instead.
        hub.publish(scan(3, true));
        let mut back = Box::pin(events(hub.clone(), viewer(true), Some(after), stopping.clone(), None));
        let sent = next(&mut back).await.unwrap_or_default();
        assert!(sent.contains(&Uuid::from_u128(3).to_string()), "{sent}");
        assert!(tokio::time::timeout(Duration::from_millis(50), back.next()).await.is_err(), "nothing more");

        // One that missed too much gets `reset`, then the scans running.
        let mut reset = Box::pin(events(hub.clone(), viewer(true), Some(1), stopping.clone(), None));
        assert!(next(&mut reset).await.unwrap_or_default().contains("event: reset"));
        let sent = next(&mut reset).await.unwrap_or_default();
        assert!(sent.contains("event: scan_started") && sent.contains(&Uuid::from_u128(3).to_string()), "{sent}");
        let mut member = Box::pin(events(hub.clone(), viewer(false), Some(1), stopping, None));
        assert!(next(&mut member).await.unwrap_or_default().contains("event: reset"));
        let sent = next(&mut member).await.unwrap_or_default();
        assert!(sent.contains("event: scan_started") && !sent.contains(&Uuid::from_u128(3).to_string()), "{sent}");
    }

    #[tokio::test]
    async fn a_reconnecting_client_gets_what_it_missed_or_reset() {
        let (_clock, hub) = hub();
        let a = hub.publish(event(Audience::Everyone));
        let b = hub.publish(event(Audience::Everyone));

        let (_stop, stopping) = stopping();
        let mut caught_up = Box::pin(events(hub.clone(), viewer(false), Some(a), stopping.clone(), None));
        let sent = next(&mut caught_up).await.unwrap_or_default();
        assert!(sent.contains(&format!("id: {b}")), "{sent}");

        let mut from_elsewhere = Box::pin(events(hub.clone(), viewer(false), Some(1), stopping, None));
        let sent = next(&mut from_elsewhere).await.unwrap_or_default();
        assert!(sent.contains("event: reset") && sent.contains(&format!("id: {b}")), "{sent}");
    }
}
