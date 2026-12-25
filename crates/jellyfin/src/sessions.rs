//! Sessions and remote control (jellyfin.md#sessions-and-remote-control):
//! what an app says it can do, the app as a target the account's remotes
//! control, and the app as a remote of the account's other targets.
//!
//! **What an app can do** is what it last said in
//! `/Sessions/Capabilities` (`SupportsMediaControl`, `SupportedCommands`,
//! `PlayableMediaTypes`), kept in memory for its sign-in, as Jellyfin keeps
//! it for its session: a restart forgets it, and the app says it again as
//! it connects.
//!
//! **An app as a target**: one that takes media control, while its
//! `/socket` is open, is registered in [`targets`] as a player of its
//! sign-in's account and profile, under an id made from its sign-in, so a
//! remote's choice survives a reconnect. Its state is its last report
//! (`/Sessions/Playing`, `/Progress`, `/Stopped`); a command is passed on
//! over its socket as Jellyfin would (`Playstate`, `GeneralCommand`,
//! `Play`). Jellyfin's apps don't answer commands, so a command is carried
//! out once it's on its way.
//!
//! **An app as a remote**: `GET /Sessions` lists the targets its profile
//! sees ([`targets::Targets::list`]: its account's, never another's), in
//! Jellyfin's session shape, and `/Sessions/{id}/…` sends them commands
//! through [`targets::Targets::send`], by the same rules as the server's
//! own remote control.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use targets::{
    Capability, Command, Description, Playing, Reach, Registration, Sent, TargetError, TargetKind, TargetState, Track,
    Volume, Who,
};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::client::{Body, Q, field};
use crate::erased::{erased, get, post};
use crate::ids::{hex, parse};
use crate::items::{TICKS_PER_MS, tag};
use crate::{Caller, Client, Inner, Jellyfin, JfError, JfResult};

/// Apps whose capabilities are kept at most; past that, those of apps
/// without a socket open longest unseen are forgotten.
const APPS_AT_MOST: usize = 4096;
/// The most commands an app may list as supported, and the longest name
/// of one: longer lists and names aren't read.
const COMMANDS_AT_MOST: usize = 128;
const NAME_AT_MOST: usize = 64;
/// Messages waiting to go out on an app's socket: past that, a command is
/// refused as the app being busy.
pub(crate) const OUTBOX: usize = 32;
/// The longest message shown with `/Message`, in characters.
const MESSAGE_AT_MOST: usize = 500;
/// The longest a message stays on screen, in milliseconds.
const MESSAGE_SHOWN_AT_MOST_MS: i64 = 60_000;
/// How much a volume step moves the level.
const VOLUME_STEP: u8 = 5;

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/sessions", get(sessions))
        .route("/sessions/capabilities", post(capabilities))
        .route("/sessions/capabilities/full", post(capabilities_full))
        .route("/sessions/{id}/playing", post(play))
        .route("/sessions/{id}/playing/{command}", post(playstate))
        .route("/sessions/{id}/command", post(general_command_route))
        .route("/sessions/{id}/command/{command}", post(named_command))
        .route("/sessions/{id}/message", post(message))
        .route("/sessions/{id}/viewing", post(accepted))
        .route("/sessions/{id}/system/{command}", post(not_supported))
        .route("/sessions/{id}/user/{user}", post(not_supported).delete(erased(not_supported)))
}

/// What an app said it can do (`ClientCapabilitiesDto`). Kept with its
/// sign-in as JSON ([`Capabilities::kept`]), so a restart doesn't lose it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Capabilities {
    pub(crate) media_control: bool,
    /// `GeneralCommandType` names, as the app sent them.
    pub(crate) commands: Vec<String>,
    /// `MediaType` names: `Video`, `Audio`, …
    pub(crate) media_types: Vec<String>,
}

impl Capabilities {
    pub(crate) fn supports(&self, command: &str) -> bool {
        self.commands.iter().any(|c| c.eq_ignore_ascii_case(command))
    }

    /// What the app can be told to do, as a target. Moving what plays
    /// (`Playstate`) is what every app taking media control takes.
    pub(crate) fn can(&self) -> Vec<Capability> {
        let mut can = Vec::new();
        if self.media_types.iter().any(|t| t.eq_ignore_ascii_case("Video")) {
            can.push(Capability::Play);
        }
        can.extend([Capability::Pause, Capability::Seek, Capability::Next, Capability::Previous]);
        if self.supports("SetAudioStreamIndex") || self.supports("SetSubtitleStreamIndex") {
            can.push(Capability::Tracks);
        }
        can.push(Capability::Stop);
        if self.supports("SetVolume") {
            can.push(Capability::Volume);
        }
        can
    }

    /// As a sign-in keeps it.
    fn kept(kept: Option<&str>) -> Option<Self> {
        let kept: Self = serde_json::from_str(kept?).ok()?;
        // Bounded again, as when it was said.
        Some(Self::bounded(kept.media_control, kept.commands, kept.media_types))
    }

    /// From `/Sessions/Capabilities`' query.
    fn of_query(q: &Q) -> Self {
        Self::bounded(
            q.flag("SupportsMediaControl").unwrap_or(false),
            q.list("SupportedCommands"),
            q.list("PlayableMediaTypes"),
        )
    }

    /// From `/Sessions/Capabilities/Full`'s body, its keys in any case.
    fn of_body(body: &Body) -> Self {
        let list = |name: &str| -> Vec<String> {
            body.get(name)
                .and_then(Value::as_array)
                .map(|values| values.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default()
        };
        Self::bounded(
            body.flag("SupportsMediaControl").unwrap_or(false),
            list("SupportedCommands"),
            list("PlayableMediaTypes"),
        )
    }

    fn bounded(media_control: bool, commands: Vec<String>, media_types: Vec<String>) -> Self {
        let keep = |names: Vec<String>| -> Vec<String> {
            let mut kept: Vec<String> = Vec::new();
            for name in names.into_iter().take(COMMANDS_AT_MOST) {
                let fits =
                    !name.is_empty() && name.len() <= NAME_AT_MOST && name.bytes().all(|b| b.is_ascii_alphanumeric());
                if fits && !kept.iter().any(|k| k.eq_ignore_ascii_case(&name)) {
                    kept.push(name);
                }
            }
            kept
        };
        Self { media_control, commands: keep(commands), media_types: keep(media_types) }
    }
}

/// What an app says of itself in its `Authorization` header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AppName {
    /// The app: "Swiftfin iOS".
    pub(crate) app: String,
    pub(crate) version: String,
    /// The device: "Sam's iPhone".
    pub(crate) device: String,
    /// The app's own id for its device.
    pub(crate) device_id: String,
}

impl AppName {
    pub(crate) fn of(client: &Client, token: &accounts::TokenViewer) -> Self {
        Self {
            app: client.app.clone().unwrap_or_default(),
            version: client.version.clone().unwrap_or_default(),
            device: client.device.clone().unwrap_or_default(),
            device_id: client.device_id.clone().unwrap_or_else(|| token.device_id.clone()),
        }
    }

    /// As the app named itself when it signed in.
    fn signed_in(token: &accounts::TokenViewer) -> Self {
        Self {
            app: token.app.clone(),
            version: token.version.clone(),
            device: token.device.clone(),
            device_id: token.device_id.clone(),
        }
    }

    /// The app's name and version, as the web client shows it.
    fn app_and_version(&self) -> Option<String> {
        let both = format!("{} {}", self.app, self.version);
        let both = targets::cut(both.trim().to_owned());
        (!both.is_empty()).then_some(both)
    }

    /// Whether the app runs on a TV, by its own name ("Swiftfin tvOS",
    /// "Jellyfin for Tizen"), else by its device's as it says it ("Apple
    /// TV", "AppleTV14,1"), which on a phone may be what its owner calls
    /// it: apps send nothing else that tells.
    fn on_tv(&self) -> bool {
        let says = |name: &str, one_of: &[&str]| {
            let name = name.to_lowercase();
            name.split(|c: char| !c.is_alphanumeric()).any(|word| one_of.contains(&word))
        };
        let phone = |name: &str| says(name, &["ios", "ipados", "iphone", "ipad", "mobile", "phone", "tablet"]);
        let tv = |name: &str| {
            says(name, &["tv", "tvos", "androidtv", "googletv", "firetv", "tizen", "webos", "roku"])
                || name.to_lowercase().contains("appletv")
        };
        !phone(&self.app) && (tv(&self.app) || (tv(&self.device) && !phone(&self.device)))
    }
}

/// An app's sign-in, as its target knows it.
#[derive(Debug, Clone)]
pub(crate) struct SignIn {
    pub(crate) token: Uuid,
    pub(crate) who: Who,
    pub(crate) admin: bool,
    /// The device it signed in on, as the app named it.
    pub(crate) device_id: String,
    /// What it last said it can do, and its name as it signed in, as its
    /// sign-in keeps them: read when it's new here.
    capabilities: Option<String>,
    name: AppName,
}

impl SignIn {
    pub(crate) fn of(token: &accounts::TokenViewer) -> Self {
        Self {
            token: token.id,
            who: Who { account: token.account, profile: token.profile },
            admin: token.role.is_admin(),
            device_id: token.device_id.clone(),
            capabilities: token.capabilities.clone(),
            name: AppName::signed_in(token),
        }
    }
}

/// What a socket is sent: a message as Jellyfin writes it.
pub(crate) type Outbox = mpsc::Sender<String>;

/// An app's sign-in as the server knows it: what it said it can do, its
/// sockets, and its place among the targets while it's one.
struct App {
    target: Arc<AppTarget>,
    capabilities: Option<Capabilities>,
    /// Its open sockets, by their numbers, the newest last: messages go to
    /// the newest.
    sockets: Vec<(u64, Outbox)>,
    registration: Option<Registration>,
    /// When it last said anything, for forgetting the longest unseen.
    seen: u64,
}

/// Every app this server heard from, by its sign-in's token id. What one
/// can do is kept with its sign-in too, so one forgotten here (a restart,
/// or past [`APPS_AT_MOST`]) is a target again as its socket opens.
#[derive(Default)]
pub(crate) struct Apps {
    by_token: HashMap<Uuid, App>,
    /// A number for each socket opened, and each thing an app said.
    next: u64,
}

impl Apps {
    fn tick(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    /// The app of `sign_in`, made if new, as last named and with its role
    /// as it is now; and whether its name changed.
    fn app(&mut self, inner: &Arc<Inner>, sign_in: &SignIn, name: &AppName) -> (&mut App, bool) {
        let seen = self.tick();
        if !self.by_token.contains_key(&sign_in.token) && self.by_token.len() >= APPS_AT_MOST {
            // Of those with no socket open, the longest unseen: what it can
            // do comes back from its sign-in when it's seen again.
            let oldest = self.by_token.iter().filter(|(_, a)| a.sockets.is_empty()).min_by_key(|(_, a)| a.seen);
            if let Some(oldest) = oldest.map(|(id, _)| *id) {
                self.by_token.remove(&oldest);
            }
        }
        let app = self.by_token.entry(sign_in.token).or_insert_with(|| {
            let target = AppTarget::new(inner, sign_in);
            // A request may name no one: a socket opened by its token alone.
            target.named(&sign_in.name);
            App {
                target: Arc::new(target),
                capabilities: Capabilities::kept(sign_in.capabilities.as_deref()),
                sockets: Vec::new(),
                registration: None,
                seen,
            }
        });
        app.seen = seen;
        app.target.admin.store(sign_in.admin, Ordering::Relaxed);
        let renamed = app.target.named(name);
        (app, renamed)
    }

    pub(crate) fn target(&self, token: Uuid) -> Option<Arc<AppTarget>> {
        self.by_token.get(&token).map(|a| a.target.clone())
    }

    /// The app as a target by its target's id.
    fn by_target(&self, id: Uuid) -> Option<Arc<AppTarget>> {
        self.by_token.values().find(|a| a.target.id == id).map(|a| a.target.clone())
    }
}

impl App {
    /// Registered while it takes media control and a socket of its is
    /// open; listeners told when what it is or can do changed. What's no
    /// longer registered is given back, to drop outside the lock.
    #[must_use]
    fn place(&mut self, targets: &targets::Targets, renamed: bool) -> Option<Registration> {
        let capabilities = self.capabilities.as_ref().filter(|c| c.media_control);
        let (Some(capabilities), Some((_, outbox))) = (capabilities, self.sockets.last()) else {
            self.target.unlink();
            return self.registration.take();
        };
        let changed = self.target.link(capabilities, outbox.clone());
        match &self.registration {
            // The same target, still registered: told, not added again,
            // which would take it away with the registration it replaced.
            Some(_) if changed || renamed => targets.changed(self.target.id),
            Some(_) => {}
            None => self.registration = Some(targets.add(self.target.id, self.target.clone())),
        }
        None
    }
}

/// A Jellyfin app as a target.
pub(crate) struct AppTarget {
    pub(crate) id: Uuid,
    who: Who,
    token: Uuid,
    /// The device its plays are playback's sessions on.
    device: Uuid,
    /// Its device among the account's devices, which every sign-in there
    /// shares: called by the name the person gave it.
    app_device: Uuid,
    /// Whether its profile is an administrator, as last seen: for what it
    /// may play.
    admin: AtomicBool,
    description: Mutex<Description>,
    name: Mutex<AppName>,
    state: Mutex<TargetState>,
    /// The work its state names, with what's known of it, to see whether a
    /// report moved to another.
    now: Mutex<Option<NowPlaying>>,
    /// What it plays and what it played: a report for a work since
    /// stopped or replaced came late, and isn't taken.
    plays: Mutex<Plays>,
    outbox: Mutex<Option<Outbox>>,
    /// What it said it can do, while it's linked to its socket.
    capabilities: Mutex<Capabilities>,
    /// The API, for what a command needs (the title's ids and resume point).
    inner: Weak<Inner>,
}

/// What an app plays, as its reports said, with what's known of the work.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NowPlaying {
    work: Uuid,
    /// The copy its play asked for, which may be gone.
    asked: Option<Uuid>,
    title: String,
    duration_ms: Option<i64>,
    audio: Vec<Track>,
    subtitles: Vec<Track>,
}

/// The works an app played and moved on from, by its reports, to tell a
/// report that came late from one for what it plays now. Reports carry no
/// order of their own, but most name the play they're of (its
/// `PlaySessionId`), which the server gave out in order: a report of a
/// play older than the latest started came late, a start too. A report
/// naming no play known is judged: a work replaced by another's start is
/// over until it's started again; one stopped, over up to where it
/// stopped (a restart, as on a change of version, goes on past it).
#[derive(Debug, Default)]
struct Plays {
    /// The order of the latest play whose start was taken.
    latest: Option<u64>,
    /// The work its latest `/Sessions/Playing` started.
    started: Option<Uuid>,
    /// Works replaced by another's start since: the latest few.
    replaced: Vec<Uuid>,
    /// The work it last stopped, and where (unknown: anywhere).
    stopped: Option<(Uuid, Option<i64>)>,
}

/// How many replaced works an app's reports are checked against.
const REPLACED_AT_MOST: usize = 4;

impl Plays {
    /// Whether a report of the play `order` (when it named one known) is
    /// in order: not of a play older than the latest started. A start in
    /// order is noted as the latest.
    fn in_order(&mut self, order: Option<u64>, start: bool) -> bool {
        let Some(order) = order else { return true };
        if self.latest.is_some_and(|latest| order < latest) {
            return false;
        }
        if start {
            self.latest = Some(order);
        }
        true
    }

    /// A start is always taken; progress for a work replaced, or from
    /// before where it stopped, came late; so did a stop for one replaced.
    fn would_take(&self, reported: &AppReported) -> bool {
        match reported {
            AppReported::Started(_) => true,
            AppReported::Progress(report) => {
                let before_stop = match self.stopped {
                    Some((work, at)) if work == report.work => at.is_none_or(|at| report.position_ms <= at),
                    _ => false,
                };
                !self.replaced.contains(&report.work) && !before_stop
            }
            AppReported::Stopped(work, _) => !self.replaced.contains(work),
        }
    }

    /// Notes a start: the work it replaced is over.
    fn started(&mut self, work: Uuid) {
        self.replaced.retain(|w| *w != work);
        if self.stopped.is_some_and(|(w, _)| w == work) {
            self.stopped = None;
        }
        if let Some(before) = self.started.replace(work).filter(|w| *w != work) {
            self.over(before);
        }
    }

    /// Notes that its cast receiver started something: what it played last
    /// is over, wherever a late report says it was, until it starts it
    /// again.
    fn handed_over(&mut self) {
        if let Some((_, at)) = &mut self.stopped {
            *at = None;
        }
        if let Some(work) = self.started.take() {
            self.over(work);
        }
    }

    fn over(&mut self, work: Uuid) {
        if self.replaced.len() >= REPLACED_AT_MOST {
            self.replaced.remove(0);
        }
        self.replaced.push(work);
    }

    /// Notes a stop that was taken.
    fn stopped(&mut self, work: Uuid, at: Option<i64>) {
        if self.started == Some(work) {
            self.started = None;
        }
        self.stopped = Some((work, at));
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A report's place in a play: its start, its progress, or its stop.
pub(crate) enum AppReported {
    Started(AppReport),
    Progress(AppReport),
    /// Its work, and where it stopped where it said.
    Stopped(Uuid, Option<i64>),
}

impl AppTarget {
    fn new(inner: &Arc<Inner>, sign_in: &SignIn) -> Self {
        Self {
            id: inner.keys.app_target(sign_in.who.account, sign_in.token),
            who: sign_in.who,
            token: sign_in.token,
            device: inner.keys.device(sign_in.token, &sign_in.device_id),
            app_device: inner.keys.app_device(sign_in.who.account, &sign_in.device_id),
            admin: AtomicBool::new(sign_in.admin),
            description: Mutex::new(Description {
                // Until it says its name.
                name: "Jellyfin".to_owned(),
                kind: TargetKind::JellyfinApp,
                can: Vec::new(),
                profile: Some(sign_in.who.profile),
                device: None,
                browser: None,
                system: None,
                app: None,
                on_tv: false,
            }),
            name: Mutex::new(AppName::default()),
            state: Mutex::new(TargetState::default()),
            now: Mutex::new(None),
            plays: Mutex::new(Plays::default()),
            outbox: Mutex::new(None),
            capabilities: Mutex::new(Capabilities::default()),
            inner: Arc::downgrade(inner),
        }
    }

    /// Named as it says it's called: whether its name or app changed.
    fn named(&self, name: &AppName) -> bool {
        if name.app.is_empty() && name.device.is_empty() {
            return false;
        }
        *lock(&self.name) = name.clone();
        let mut description = lock(&self.description);
        // Its device's name, else its app's.
        let named = if name.device.trim().is_empty() { &name.app } else { &name.device };
        let named = targets::cut(named.trim().to_owned());
        let app = name.app_and_version();
        let on_tv = name.on_tv();
        let changed = description.name != named || description.app != app || description.on_tv != on_tv;
        description.name = named;
        description.app = app;
        description.on_tv = on_tv;
        changed
    }

    /// Linked to its socket, with what it can do: whether that changed.
    fn link(&self, capabilities: &Capabilities, outbox: Outbox) -> bool {
        let can = capabilities.can();
        *lock(&self.outbox) = Some(outbox);
        *lock(&self.capabilities) = capabilities.clone();
        let mut description = lock(&self.description);
        let changed = description.can != can;
        description.can = can;
        changed
    }

    fn unlink(&self) {
        *lock(&self.outbox) = None;
    }

    /// Its state, from a report: whether it changed. A report for a work
    /// it stopped or moved on from since came late, and changes nothing;
    /// nor does a stop for another work than the one its state names.
    fn reported(&self, reported: AppReported) -> bool {
        if !self.would_take(&reported) {
            return false;
        }
        let state = match reported {
            AppReported::Stopped(work, at) => {
                if lock(&self.state).work.is_some_and(|playing| playing != work) {
                    return false;
                }
                // Noted only once taken: one for another work ends nothing.
                lock(&self.plays).stopped(work, at);
                TargetState::default()
            }
            AppReported::Started(report) | AppReported::Progress(report) => {
                let now = lock(&self.now).clone().filter(|n| n.work == report.work);
                let Some(now) = now else { return false };
                TargetState {
                    playing: if report.paused { Playing::Paused } else { Playing::Playing },
                    work: Some(report.work),
                    title: Some(now.title.clone()),
                    channel: None,
                    position_ms: Some(report.position_ms),
                    duration_ms: now.duration_ms,
                    volume: report.volume,
                    audio: report.audio,
                    subtitles: report.subtitles.filter(|s| *s >= 0),
                    audio_tracks: now.audio.clone(),
                    subtitle_tracks: now.subtitles.clone(),
                    problem: None,
                }
                .bounded()
            }
        };
        let mut held = lock(&self.state);
        if *held == state {
            return false;
        }
        *held = state;
        true
    }

    /// Its cast receiver plays in its place: whether its state changed.
    fn handed_over(&self) -> bool {
        lock(&self.plays).handed_over();
        std::mem::take(&mut *lock(&self.state)).playing != Playing::Idle
    }

    /// Whether a report would be taken, as [`AppTarget::reported`] takes
    /// it: not one that came late.
    fn would_take(&self, reported: &AppReported) -> bool {
        lock(&self.plays).would_take(reported)
    }

    /// Notes that it started `work`, of the play `order`, whatever becomes
    /// of the report; false, and nothing noted, when it came late.
    fn started(&self, work: Uuid, order: Option<u64>) -> bool {
        let mut plays = lock(&self.plays);
        if !plays.in_order(order, true) {
            return false;
        }
        plays.started(work);
        true
    }

    /// Whether a report of the play `order` came in order.
    fn in_order(&self, order: Option<u64>) -> bool {
        lock(&self.plays).in_order(order, false)
    }

    /// Whether what's known of the work it plays is `work`'s, for `copy`.
    fn knows(&self, work: Uuid, copy: Option<Uuid>) -> bool {
        lock(&self.now).as_ref().is_some_and(|n| n.work == work && (copy.is_none() || n.asked == copy))
    }

    fn knew(&self, now: NowPlaying) {
        *lock(&self.now) = Some(now);
    }

    fn app_name(&self) -> AppName {
        lock(&self.name).clone()
    }

    fn supports(&self, command: &str) -> bool {
        lock(&self.capabilities).supports(command)
    }

    /// Passes `messages` on to its socket, all or none.
    fn pass(&self, messages: Vec<String>) -> Result<(), TargetError> {
        let outbox = lock(&self.outbox).clone().ok_or(TargetError::Gone)?;
        if outbox.is_closed() {
            return Err(TargetError::Gone);
        }
        // Room for every one at once, so a command isn't half carried out.
        let permits = match outbox.try_reserve_many(messages.len()) {
            Ok(permits) => permits,
            Err(mpsc::error::TrySendError::Full(())) => return Err(TargetError::Busy),
            Err(mpsc::error::TrySendError::Closed(())) => return Err(TargetError::Gone),
        };
        for (permit, message) in permits.zip(messages) {
            permit.send(message);
        }
        Ok(())
    }

    /// Shows a message on the app (`DisplayMessage`), where it takes it.
    pub(crate) fn show(&self, header: &str, text: &str, timeout_ms: Option<i64>) -> Result<(), TargetError> {
        let mut arguments = serde_json::Map::new();
        arguments.insert("Header".into(), header.into());
        arguments.insert("Text".into(), text.into());
        if let Some(ms) = timeout_ms {
            arguments.insert("TimeoutMs".into(), ms.to_string().into());
        }
        let inner = self.inner.upgrade().ok_or(TargetError::Gone)?;
        self.pass(vec![general_command(&inner, "DisplayMessage", arguments, self.who.profile)])
    }

    /// Stopped by an administrator in Activity (web.md#activity): their
    /// message shown first where the app shows messages, then what plays
    /// stopped, as Jellyfin's own Stop with a message does.
    pub(crate) fn stopped(&self, by: &str, message: Option<&str>) -> Result<(), TargetError> {
        let inner = self.inner.upgrade().ok_or(TargetError::Gone)?;
        let mut messages = Vec::new();
        if let Some(text) = message.filter(|_| self.takes_messages()) {
            let mut arguments = serde_json::Map::new();
            arguments.insert("Header".into(), targets::cut(by.to_owned()).into());
            arguments.insert("Text".into(), text.into());
            arguments.insert("TimeoutMs".into(), MESSAGE_SHOWN_AT_MOST_MS.to_string().into());
            messages.push(general_command(&inner, "DisplayMessage", arguments, self.who.profile));
        }
        messages.push(playstate_message(&inner, "Stop", None, self.who.profile));
        self.pass(messages)
    }

    /// Its channel ended other than by its own player (taken over, taken
    /// for a recording, gone offline): what plays stopped, then why, where
    /// the app shows messages (jellyfin.md#live-tv).
    pub(crate) fn live_ended(&self, header: &str, text: &str) -> Result<(), TargetError> {
        let inner = self.inner.upgrade().ok_or(TargetError::Gone)?;
        let mut messages = vec![playstate_message(&inner, "Stop", None, self.who.profile)];
        if self.takes_messages() {
            let mut arguments = serde_json::Map::new();
            arguments.insert("Header".into(), header.into());
            arguments.insert("Text".into(), text.into());
            arguments.insert("TimeoutMs".into(), MESSAGE_SHOWN_AT_MOST_MS.to_string().into());
            messages.push(general_command(&inner, "DisplayMessage", arguments, self.who.profile));
        }
        self.pass(messages)
    }

    /// Whether it shows messages: it said so, and its socket is open.
    fn takes_messages(&self) -> bool {
        lock(&self.outbox).is_some() && self.supports("DisplayMessage")
    }
}

/// A report's state, read.
pub(crate) struct AppReport {
    pub(crate) work: Uuid,
    pub(crate) position_ms: i64,
    pub(crate) paused: bool,
    pub(crate) volume: Option<Volume>,
    pub(crate) audio: Option<i64>,
    pub(crate) subtitles: Option<i64>,
}

impl AppReport {
    pub(crate) fn of(body: &Body, work: Uuid, position_ms: i64, paused: bool) -> Self {
        let level = body.number("VolumeLevel").map(|l| u8::try_from(l.clamp(0, 100)).unwrap_or(100));
        let muted = body.flag("IsMuted");
        let volume = match (level, muted) {
            (None, None) => None,
            (level, muted) => Some(Volume { level: level.unwrap_or(100), muted: muted.unwrap_or(false) }),
        };
        Self {
            work,
            position_ms,
            paused,
            volume,
            audio: body.number("AudioStreamIndex"),
            subtitles: body.number("SubtitleStreamIndex"),
        }
    }
}

impl targets::Target for AppTarget {
    fn describe(&self) -> Description {
        lock(&self.description).clone()
    }

    fn state(&self) -> TargetState {
        lock(&self.state).clone()
    }

    fn reach(&self, who: &Who) -> Reach {
        targets::player_reach(self.who, who)
    }

    fn session(&self) -> Option<Uuid> {
        // While it plays nothing, one there is its cast receiver's, which
        // plays with its token.
        if lock(&self.state).playing == Playing::Idle {
            return None;
        }
        self.inner.upgrade()?.playback.live_session(self.who.profile, self.device)
    }

    fn on(&self) -> Option<targets::AccountDevice> {
        Some(targets::AccountDevice { account: self.who.account, id: self.app_device, app: true })
    }

    fn send(&self, command: Command, from: Who) -> Sent<'_> {
        Box::pin(async move {
            let inner = self.inner.upgrade().ok_or(TargetError::Gone)?;
            let messages = command_messages(&Jellyfin { inner }, self, command, from).await?;
            self.pass(messages)
        })
    }
}

/// A message to an app's socket, as Jellyfin writes them: its type, a new
/// id, and its data.
pub(crate) fn socket_message(inner: &Inner, kind: &str, data: Option<Value>) -> String {
    let mut message = serde_json::Map::new();
    message.insert("MessageType".into(), kind.into());
    message.insert("MessageId".into(), hex(inner.context.new_id()).into());
    if let Some(data) = data {
        message.insert("Data".into(), data);
    }
    Value::Object(message).to_string()
}

fn playstate_message(inner: &Inner, command: &str, seek_ticks: Option<i64>, from: Uuid) -> String {
    let mut data = json!({ "Command": command, "ControllingUserId": hex(from) });
    if let Some(ticks) = seek_ticks {
        data["SeekPositionTicks"] = ticks.into();
    }
    socket_message(inner, "Playstate", Some(data))
}

fn general_command(inner: &Inner, name: &str, arguments: serde_json::Map<String, Value>, from: Uuid) -> String {
    let data = json!({ "Name": name, "ControllingUserId": hex(from), "Arguments": arguments });
    socket_message(inner, "GeneralCommand", Some(data))
}

/// `command`, from `from`, as the messages `app` is sent: one, but for
/// tracks and volume, which Jellyfin sends one by one. What the app didn't
/// say it takes is refused rather than sent to be ignored.
async fn command_messages(
    jellyfin: &Jellyfin,
    app: &AppTarget,
    command: Command,
    from: Who,
) -> Result<Vec<String>, TargetError> {
    let inner = &jellyfin.inner;
    let by = from.profile;
    let needs = command.needs();
    let general = |name: &str, arguments: serde_json::Map<String, Value>| {
        if app.supports(name) {
            Ok(general_command(inner, name, arguments, by))
        } else {
            Err(TargetError::NotSupported(needs))
        }
    };
    let messages = match command {
        Command::Play { work, start_ms, copy, audio, subtitles, from: played_from, then, .. } => {
            // An app keeps its own queue: it's sent what would go in Up
            // next here, a whole show as its next episode.
            let then = match then {
                Some(then) if !then.is_empty() => titles_after(jellyfin, app, &then).await,
                _ => Vec::new(),
            };
            let play =
                Play { work, start_ms, copy, audio, subtitles, by, then, from: played_from, command: PlayCommand::Now };
            vec![play_message(jellyfin, app, play).await?]
        }
        Command::Pause => vec![playstate_message(inner, "Pause", None, by)],
        Command::Resume => vec![playstate_message(inner, "Unpause", None, by)],
        Command::Seek { position_ms } => {
            vec![playstate_message(inner, "Seek", Some(position_ms.saturating_mul(TICKS_PER_MS)), by)]
        }
        Command::Next => vec![playstate_message(inner, "NextTrack", None, by)],
        Command::Previous => vec![playstate_message(inner, "PreviousTrack", None, by)],
        Command::Stop => vec![playstate_message(inner, "Stop", None, by)],
        Command::Tracks { audio, subtitles } => {
            let mut messages = Vec::new();
            if let Some(audio) = audio {
                messages.push(general("SetAudioStreamIndex", index(audio))?);
            }
            if let Some(subtitles) = subtitles {
                messages.push(general("SetSubtitleStreamIndex", index(subtitles.unwrap_or(-1)))?);
            }
            messages
        }
        Command::Volume { level, muted } => {
            let mut messages = Vec::new();
            if let Some(level) = level {
                let mut arguments = serde_json::Map::new();
                arguments.insert("Volume".into(), level.to_string().into());
                messages.push(general("SetVolume", arguments)?);
            }
            if let Some(muted) = muted {
                messages.push(general(if muted { "Mute" } else { "Unmute" }, serde_json::Map::new())?);
            }
            messages
        }
    };
    // Tracks or volume that change nothing.
    if messages.is_empty() {
        return Err(TargetError::NotSupported(needs));
    }
    Ok(messages)
}

/// `works` as `app`'s own queue takes them, within its profile's limits;
/// none where they can't be: the title they follow plays all the same.
async fn titles_after(jellyfin: &Jellyfin, app: &AppTarget, works: &[Uuid]) -> Vec<Uuid> {
    let inner = &jellyfin.inner;
    let profile = app.who.profile;
    let Ok(limits) = inner.seer.effective(profile, app.admin.load(Ordering::Relaxed)).await else { return Vec::new() };
    inner.playback.queue_titles(profile, limits.access, works).await.unwrap_or_else(|err| {
        tracing::debug!("titles after the one played aren't sent to a Jellyfin app: {err}");
        Vec::new()
    })
}

fn index(index: i64) -> serde_json::Map<String, Value> {
    let mut arguments = serde_json::Map::new();
    arguments.insert("Index".into(), index.to_string().into());
    arguments
}

/// A play command's fields, and who sent it.
struct Play {
    work: Uuid,
    start_ms: Option<i64>,
    copy: Option<Uuid>,
    audio: Option<i64>,
    subtitles: Option<Option<i64>>,
    by: Uuid,
    /// Titles after it, for the app's own queue: those its profile sees.
    then: Vec<Uuid>,
    /// The list it's played from (a remote's Play from a playlist): with
    /// no `then`, the list's titles after it go in the app's own queue.
    from: Option<targets::PlayedFrom>,
    command: PlayCommand,
}

/// Of a list's titles `works`, those after `work`: after its place `at`
/// when that's it, else after its first place. None, without it.
fn after_in_list(works: &[Uuid], work: Uuid, at: Option<u32>) -> Vec<Uuid> {
    let at = at.and_then(|at| usize::try_from(at).ok()).filter(|at| works.get(*at) == Some(&work));
    let Some(at) = at.or_else(|| works.iter().position(|w| *w == work)) else { return Vec::new() };
    works[at + 1..].to_vec()
}

/// `Play`: the title, from where it was asked to start or else the app's
/// profile's resume point, with the copy and tracks chosen, and the titles
/// after it the app's profile sees, with the `PlayCommand` it came with (a
/// Jellyfin app keeps its own queue). A first title the app's profile may
/// not see isn't sent.
async fn play_message(jellyfin: &Jellyfin, app: &AppTarget, play: Play) -> Result<String, TargetError> {
    let inner = &jellyfin.inner;
    let broken = || TargetError::Said(targets::Refusal::Broken, i18n::Text::new("jellyfin.unreadable"));
    let profile = app.who.profile;
    let limits = inner.seer.effective(profile, app.admin.load(Ordering::Relaxed)).await.map_err(|err| {
        tracing::warn!("a Jellyfin app's limits can't be read: {err}");
        broken()
    })?;
    let read = async {
        let Some(found) = inner.catalog.work_to_play(&limits.access, play.work).await? else {
            return Ok(None);
        };
        let resume = match play.start_ms {
            Some(_) => None,
            None => inner.catalog.people_data(profile, &[play.work]).await?.get(&play.work).and_then(|d| d.resume),
        };
        let list = play.from.filter(|_| play.then.is_empty()).and_then(|from| {
            let kind = match from.kind {
                targets::FromKind::Playlist => catalog::ListKind::Playlist,
                targets::FromKind::Collection => catalog::ListKind::Collection,
                targets::FromKind::BoxSet => catalog::ListKind::BoxSet,
                // A show's next episodes are the app's to find.
                targets::FromKind::Show => return None,
            };
            Some((kind, from))
        });
        let from_list = list.is_some();
        let after = match list {
            Some((kind, from)) => match inner.catalog.list_items(&limits.access, profile, kind, from.id).await? {
                Some(items) => after_in_list(&items.works, play.work, from.at),
                None => Vec::new(),
            },
            None => play.then,
        };
        let seen = inner.catalog.queue_titles(&limits.access, &after).await?;
        let seen: HashMap<Uuid, &catalog::QueueTitle> = seen.iter().map(|t| (t.id, t)).collect();
        // A list's titles as its source would follow it here: those a
        // queue holds (no extras, nothing without a copy or not aired yet),
        // of the played title's kind.
        let kind = playback::QueueKind::of(&found.kind);
        let fits = |t: &catalog::QueueTitle| {
            !from_list
                || (inner.playback.queueable_now(t) && kind.is_some() && playback::QueueKind::of(&t.kind) == kind)
        };
        // In order, a title in it twice sent twice; as many as an add takes.
        let then: Vec<Uuid> = after
            .iter()
            .filter(|w| seen.get(*w).is_some_and(|t| fits(t)))
            .copied()
            .take(playback::ADD_AT_MOST)
            .collect();
        Ok::<_, catalog::CatalogError>(Some((found, resume.map(|r| r.position), then)))
    };
    let (found, resume, then) = match read.await {
        Ok(Some(found)) => found,
        Ok(None) => {
            return Err(TargetError::Said(targets::Refusal::NotFound, i18n::Text::new("jellyfin.titleNotSeen")));
        }
        Err(err) => {
            tracing::warn!("a title for a Jellyfin app can't be read: {err}");
            return Err(broken());
        }
    };
    let ids: Vec<String> = std::iter::once(play.work).chain(then).map(hex).collect();
    let mut data = json!({
        "ItemIds": ids,
        "PlayCommand": play.command.name(),
        "ControllingUserId": hex(play.by),
    });
    let resume = resume.filter(|_| play.command == PlayCommand::Now);
    if let Some(ms) = play.start_ms.or(resume).filter(|ms| *ms > 0) {
        data["StartPositionTicks"] = ms.saturating_mul(TICKS_PER_MS).into();
    }
    if let Some(copy) = play.copy.filter(|c| found.copies.iter().any(|f| f.id == *c)) {
        let source = inner.keys.media_source(app.token, copy);
        jellyfin.plays().source_given(&source, app.token, play.work, copy);
        data["MediaSourceId"] = source.into();
    }
    if let Some(audio) = play.audio {
        data["AudioStreamIndex"] = audio.into();
    }
    if let Some(subtitles) = play.subtitles {
        data["SubtitleStreamIndex"] = subtitles.unwrap_or(-1).into();
    }
    Ok(socket_message(inner, "Play", Some(data)))
}

impl Jellyfin {
    /// What plays for `token`'s app, with its device and app as it last said
    /// them, or as it signed in until it says them after a restart.
    pub(crate) fn client_of(&self, token: &accounts::TokenViewer, path_home: Option<bool>) -> playback::Client {
        let name = self.apps().target(token.id).map(|t| t.app_name());
        let name = name.unwrap_or_else(|| AppName::signed_in(token));
        playback::Client {
            kind: playback::ClientKind::Jellyfin,
            app: name.app_and_version(),
            device: name.device,
            account_device: Some(self.app_device(token)),
            user_agent: None,
            path_home,
            cast_by: None,
            sign_in: Some(token.id),
        }
    }

    /// Tells apps whose sessions an administrator stopped in Activity, with
    /// the message, until `changes` ends: run beside the server, for
    /// playback's changes (a channel's stop is told by
    /// `tell_live_endings`).
    pub async fn tell_stops(self, mut changes: tokio::sync::broadcast::Receiver<playback::LiveChange>) {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            let change = match changes.recv().await {
                Ok(change) => change,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            let playback::LiveChange::Stopped { session, note, .. } = change else { continue };
            let Some(token) = self.plays().token_of(session) else { continue };
            let Some(target) = self.apps().target(token) else { continue };
            if let Err(err) = target.stopped(&note.by, note.message.as_deref()) {
                tracing::info!("a Jellyfin app stopped from Activity couldn't be told: {err:?}");
            }
        }
    }

    pub(crate) fn apps(&self) -> MutexGuard<'_, Apps> {
        lock(&self.inner.apps)
    }

    /// What the app of `token` said it can do, kept for its sign-in.
    fn said_capabilities(&self, token: &accounts::TokenViewer, client: &Client, capabilities: Capabilities) {
        let targets = self.targets().clone();
        let gone = {
            let mut apps = self.apps();
            let (app, renamed) = apps.app(&self.inner, &SignIn::of(token), &AppName::of(client, token));
            app.capabilities = Some(capabilities);
            app.place(&targets, renamed)
        };
        // Dropped outside the lock: listeners are told it went.
        drop(gone);
    }

    /// The app of `token` may be a target from now: its device is called by
    /// the name the person gave it. Read once it's there, so a naming
    /// meanwhile isn't missed.
    pub(crate) async fn app_device_named(&self, token: &accounts::TokenViewer) {
        if let Some(naming) = self.app_device_naming(token).await {
            let device = targets::AccountDevice { account: token.account, id: self.app_device(token), app: true };
            self.targets().name_device(device, naming.chosen, naming.version);
        }
    }

    /// The app of `token` is known, by the name it signed in with if it
    /// hasn't been heard from since a restart: what plays with its token is
    /// shown by it.
    fn app_known(&self, token: &accounts::TokenViewer) {
        self.apps().app(&self.inner, &SignIn::of(token), &AppName::default());
    }

    /// The app of `token` asked something that lists it: known, by the name
    /// it gives now.
    fn app_seen(&self, token: &accounts::TokenViewer, client: &Client) {
        let mut apps = self.apps();
        let (app, renamed) = apps.app(&self.inner, &SignIn::of(token), &AppName::of(client, token));
        if renamed && app.registration.is_some() {
            self.targets().changed(app.target.id);
        }
    }

    /// The app of `token` opened a socket: messages for it go to `outbox`,
    /// until [`Jellyfin::socket_closed`] with the number given.
    pub(crate) fn socket_opened(&self, token: &accounts::TokenViewer, client: &Client, outbox: Outbox) -> u64 {
        let targets = self.targets().clone();
        let (number, gone) = {
            let mut apps = self.apps();
            let number = apps.tick();
            let (app, renamed) = apps.app(&self.inner, &SignIn::of(token), &AppName::of(client, token));
            app.sockets.push((number, outbox));
            (number, app.place(&targets, renamed))
        };
        drop(gone);
        number
    }

    /// The socket `number` of `token`'s app closed: messages go to another
    /// of its sockets still open, else it's no target until one opens.
    pub(crate) fn socket_closed(&self, token: Uuid, number: u64) {
        let targets = self.targets().clone();
        let gone = {
            let mut apps = self.apps();
            let Some(app) = apps.by_token.get_mut(&token) else { return };
            app.sockets.retain(|(n, _)| *n != number);
            app.place(&targets, false)
        };
        drop(gone);
    }

    /// Forgets the app of the sign-in `token`, which ended: it's no
    /// target from now on.
    pub(crate) fn forget_app(&self, token: Uuid) {
        self.settings_told().remove(&token);
        let app = self.apps().by_token.remove(&token);
        if let Some(app) = &app {
            app.target.unlink();
        }
        // Dropped outside the lock: listeners are told it went.
        drop(app);
    }

    /// A report from `caller`'s app, for its state as a target. `copy`: the
    /// copy it plays, where its play is known; `order`, the order of the
    /// play it named, where it named one known. Not a cast receiver's with
    /// the app's token: the app plays nothing then, and would be the one
    /// paused.
    pub(crate) async fn app_reported(
        &self,
        caller: &Caller,
        copy: Option<Uuid>,
        order: Option<u64>,
        reported: AppReported,
    ) {
        if caller.receiver {
            // A sign-in's device plays one thing at a time: what the app
            // played there is over, whether or not it says so.
            if matches!(reported, AppReported::Started(_))
                && let Some(target) = self.apps().target(caller.token.id)
                && target.handed_over()
            {
                self.targets().changed(target.id);
            }
            return;
        }
        let Some(target) = self.apps().target(caller.token.id) else { return };
        // A start is noted though what it plays can't be read: what it
        // replaced is over all the same.
        let in_order = match &reported {
            AppReported::Started(report) => target.started(report.work, order),
            _ => target.in_order(order),
        };
        if !in_order {
            return;
        }
        if !target.would_take(&reported) {
            return;
        }
        if let AppReported::Started(report) | AppReported::Progress(report) = &reported
            && !target.knows(report.work, copy)
        {
            match self.now_playing(caller, report.work, copy).await {
                Ok(Some(now)) => target.knew(now),
                Ok(None) => return,
                Err(err) => {
                    tracing::warn!("what a Jellyfin app plays can't be read: {err}");
                    return;
                }
            }
        }
        if target.reported(reported) {
            self.targets().changed(target.id);
        }
    }

    /// What's known of `work` for an app's state: its title, length and
    /// tracks, of `copy` or its first.
    async fn now_playing(
        &self,
        caller: &Caller,
        work: Uuid,
        copy: Option<Uuid>,
    ) -> Result<Option<NowPlaying>, catalog::CatalogError> {
        let Some(found) = self.inner.catalog.work_to_play(&caller.limits.access, work).await? else {
            return Ok(None);
        };
        let chosen = copy.and_then(|c| found.copies.iter().find(|f| f.id == c)).or(found.copies.first());
        let streams = chosen
            .and_then(|c| c.parts.first())
            .and_then(|p| p.probe.as_deref())
            .and_then(|p| serde_json::from_str::<transcoder_api::MediaInfo>(p).ok())
            .map(|info| info.streams)
            .unwrap_or_default();
        let tracks = |kind: transcoder_api::StreamKind| -> Vec<Track> {
            streams
                .iter()
                .filter(|s| s.kind == kind)
                .map(|s| Track { id: s.index, label: crate::items::stream_title(s) })
                .collect()
        };
        Ok(Some(NowPlaying {
            work,
            asked: copy,
            title: found.title.clone(),
            duration_ms: chosen.and_then(|c| c.duration),
            audio: tracks(transcoder_api::StreamKind::Audio),
            subtitles: tracks(transcoder_api::StreamKind::Subtitle),
        }))
    }
}

/// `POST /Sessions/Capabilities?PlayableMediaTypes=…&SupportedCommands=…
/// &SupportsMediaControl=…`.
async fn capabilities(State(jellyfin): State<Jellyfin>, caller: Caller, headers: HeaderMap, q: Q) -> StatusCode {
    said(&jellyfin, &caller, &headers, Capabilities::of_query(&q)).await
}

/// `POST /Sessions/Capabilities/Full`, with a `ClientCapabilitiesDto`.
async fn capabilities_full(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    headers: HeaderMap,
    body: Body,
) -> StatusCode {
    said(&jellyfin, &caller, &headers, Capabilities::of_body(&body)).await
}

/// Whether `client` says it's another app, on another device, than the one
/// that signed in with `token`: a cast receiver, handed its app's
/// (Jellyfin's and Streamyfin's name themselves `Chromecast`). An app
/// that only changed its name or its device's id is still itself.
pub(crate) fn handed_on(token: &accounts::TokenViewer, client: &Client) -> bool {
    let differs = |said: &Option<String>, signed_in: &str| {
        !signed_in.is_empty() && said.as_deref().is_some_and(|said| !said.eq_ignore_ascii_case(signed_in))
    };
    differs(&client.app, &token.app) && differs(&client.device_id, &token.device_id)
}

/// What `caller`'s app said it can do: for its sign-in in memory, and kept
/// with it. Writes go one at a time, each of what memory holds as it's
/// made, so of two said at once the later is what's kept. Not kept, it's
/// kept in memory all the same. A cast receiver says its own with its
/// app's token: taken, but the app's stay as they were.
async fn said(jellyfin: &Jellyfin, caller: &Caller, headers: &HeaderMap, capabilities: Capabilities) -> StatusCode {
    if caller.receiver {
        jellyfin.app_known(&caller.token);
        return StatusCode::NO_CONTENT;
    }
    jellyfin.said_capabilities(&caller.token, &Client::of(headers), capabilities);
    jellyfin.app_device_named(&caller.token).await;
    let _one_at_a_time = jellyfin.inner.capabilities_written.lock().await;
    let held = jellyfin.apps().by_token.get(&caller.token.id).and_then(|a| a.capabilities.clone());
    // Written only where it changes (the write says), and apps say it as
    // they connect.
    if let Some(json) = held.and_then(|c| serde_json::to_string(&c).ok())
        && let Err(err) = jellyfin.inner.accounts.keep_jellyfin_capabilities(caller.token.id, &json).await
    {
        tracing::warn!("what a Jellyfin app can do can't be kept with its sign-in: {err}");
    }
    StatusCode::NO_CONTENT
}

async fn accepted(_caller: Caller) -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn not_supported(_caller: Caller) -> JfError {
    JfError::BadRequest("jellyfin.notSupported")
}

/// A session as Jellyfin lists it (`SessionInfoDto`).
#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct SessionInfo {
    play_state: PlayState,
    additional_users: [(); 0],
    capabilities: ClientCapabilities,
    remote_end_point: &'static str,
    playable_media_types: Vec<String>,
    id: String,
    user_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_name: Option<String>,
    client: String,
    last_activity_date: String,
    last_playback_check_in: String,
    device_name: String,
    device_id: String,
    application_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    now_playing_item: Option<NowPlayingItem>,
    is_active: bool,
    supports_media_control: bool,
    supports_remote_control: bool,
    now_playing_queue: Vec<QueueItem>,
    has_custom_device_name: bool,
    server_id: String,
    supported_commands: Vec<String>,
}

/// An entry of a session's queue (`QueueItem`): its work, and the entry's
/// own id.
#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct QueueItem {
    /// The entry's work, to leave out one the profile doesn't see.
    #[serde(skip)]
    work: Uuid,
    id: String,
    playlist_item_id: String,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct ClientCapabilities {
    playable_media_types: Vec<String>,
    supported_commands: Vec<String>,
    supports_media_control: bool,
    supports_persistent_identifier: bool,
}

#[derive(Serialize, Debug, Default)]
#[serde(rename_all = "PascalCase")]
struct PlayState {
    #[serde(skip_serializing_if = "Option::is_none")]
    position_ticks: Option<i64>,
    can_seek: bool,
    is_paused: bool,
    is_muted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    volume_level: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    audio_stream_index: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subtitle_stream_index: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    media_source_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    play_method: Option<&'static str>,
    /// The queue's entry playing.
    #[serde(skip_serializing_if = "Option::is_none")]
    playlist_item_id: Option<String>,
    repeat_mode: &'static str,
    playback_order: &'static str,
}

/// What plays, as a `BaseItemDto` with what a session list shows. Its
/// pictures are as the work's item gives them: the poster in `ImageTags`
/// and the backdrop in `BackdropImageTags`, as Jellyfin keeps a kind of
/// which an item has several. `ImageTags` is always there, if empty: Home
/// Assistant reads it without asking whether it is.
///
/// An episode is an `Episode` with its show's name (`SeriesName`), its
/// season's and its own number (`ParentIndexNumber`, `IndexNumber`), its
/// still as its `Primary`, and its show's backdrop
/// (`ParentBackdropItemId`), which Home Assistant shows.
#[derive(Serialize, Debug)]
#[serde(rename_all = "PascalCase")]
struct NowPlayingItem {
    /// The work, for what's shown of it ([`NowPlayingItem::show`]).
    #[serde(skip)]
    work: Uuid,
    name: String,
    server_id: String,
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_time_ticks: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    production_year: Option<i64>,
    is_folder: bool,
    #[serde(rename = "Type")]
    kind: &'static str,
    media_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_index_number: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    index_number: Option<i64>,
    /// The last episode its file holds, for two episodes in one file.
    #[serde(skip_serializing_if = "Option::is_none")]
    index_number_end: Option<i64>,
    image_tags: BTreeMap<&'static str, String>,
    backdrop_image_tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    series_primary_image_tag: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_backdrop_item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_backdrop_image_tags: Option<Vec<String>>,
}

impl NowPlayingItem {
    /// With what's shown of its work, which the caller's profile sees.
    fn show(&mut self, shown: &HashMap<Uuid, Shown>) {
        let Some(shown) = shown.get(&self.work) else { return };
        self.production_year = shown.year;
        if let Some(poster) = &shown.poster {
            self.image_tags.insert("Primary", poster.clone());
        }
        self.backdrop_image_tags = shown.backdrop.iter().cloned().collect();
        if let Some(episode) = &shown.episode {
            self.kind = "Episode";
            self.series_id = Some(hex(episode.show));
            self.series_name = Some(episode.show_title.clone());
            self.parent_index_number = episode.season;
            self.index_number = episode.number;
            self.index_number_end = episode.last_number;
            self.series_primary_image_tag = episode.show_poster.clone();
            if let Some(backdrop) = &episode.show_backdrop {
                self.parent_backdrop_item_id = Some(hex(episode.show));
                self.parent_backdrop_image_tags = Some(vec![backdrop.clone()]);
            }
        }
    }
}

/// What a session list shows of a work that plays, beside its title.
#[derive(Debug, Default)]
struct Shown {
    year: Option<i64>,
    /// Its poster, or an episode's still.
    poster: Option<String>,
    backdrop: Option<String>,
    episode: Option<ShownEpisode>,
}

/// Where an episode that plays is in its show, and its show's pictures.
#[derive(Debug)]
struct ShownEpisode {
    show: Uuid,
    show_title: String,
    season: Option<i64>,
    number: Option<i64>,
    last_number: Option<i64>,
    show_poster: Option<String>,
    show_backdrop: Option<String>,
}

/// What the session list shows of `works`, which play: only of those
/// `access` sees, as their items would. Another's are left out, as every
/// one is when what's shown can't be read: a work isn't listed unless it's
/// known to be seen.
async fn shown_of(jellyfin: &Jellyfin, access: &catalog::Access, works: Vec<Uuid>) -> HashMap<Uuid, Shown> {
    match try_shown_of(jellyfin, access, works).await {
        Ok(shown) => shown,
        Err(err) => {
            tracing::warn!("what the sessions play can't be read, so they're listed playing no item: {err}");
            HashMap::new()
        }
    }
}

async fn try_shown_of(
    jellyfin: &Jellyfin,
    access: &catalog::Access,
    works: Vec<Uuid>,
) -> Result<HashMap<Uuid, Shown>, catalog::CatalogError> {
    let catalog = &jellyfin.inner.catalog;
    let mut seen = Vec::with_capacity(works.len());
    for work in works {
        if !seen.contains(&work) && catalog.sees(access, work).await? {
            seen.push(work);
        }
    }
    if seen.is_empty() {
        return Ok(HashMap::new());
    }
    let years = catalog.years(&seen).await?;
    let places = catalog.episode_places(access, &seen).await?;
    let mut with_shows = seen.clone();
    with_shows.extend(places.values().map(|p| p.show).filter(|show| !seen.contains(show)));
    let posters = catalog.chosen_pictures(&with_shows, "poster").await?;
    let backdrops = catalog.chosen_pictures(&with_shows, "backdrop").await?;
    let stills = catalog.chosen_pictures(&seen, "thumb").await?;
    let tag_of = |pictures: &HashMap<Uuid, catalog::Picture>, work: &Uuid| pictures.get(work).map(|p| tag(&p.hash));
    Ok(seen
        .into_iter()
        .map(|work| {
            let episode = places.get(&work).map(|place| ShownEpisode {
                show: place.show,
                show_title: place.show_title.clone(),
                season: place.season,
                number: place.number,
                last_number: place.last_number,
                show_poster: tag_of(&posters, &place.show),
                show_backdrop: tag_of(&backdrops, &place.show),
            });
            let shown = Shown {
                year: years.get(&work).copied(),
                // An episode's still is its primary picture.
                poster: if episode.is_some() { tag_of(&stills, &work) } else { tag_of(&posters, &work) },
                backdrop: tag_of(&backdrops, &work),
                episode,
            };
            (work, shown)
        })
        .collect())
}

/// The `GeneralCommandType`s a target takes, by what it can do: for an
/// app, only those it said it takes; a Google Cast device can't be muted.
fn commands_of(can: &[Capability], kind: TargetKind, app: Option<&AppTarget>) -> Vec<String> {
    // An app's, only what it said; one no longer known, nothing.
    let said = |command: &str| match app {
        Some(app) => app.supports(command),
        None => kind != TargetKind::JellyfinApp,
    };
    let mut commands = Vec::new();
    if can.contains(&Capability::Tracks) {
        commands.extend(["SetAudioStreamIndex", "SetSubtitleStreamIndex"].into_iter().filter(|c| said(c)));
    }
    if can.contains(&Capability::Volume) {
        if said("SetVolume") {
            commands.extend(["SetVolume", "VolumeUp", "VolumeDown"]);
        }
        if kind != TargetKind::GoogleCast && said("Mute") && said("Unmute") {
            commands.extend(["Mute", "Unmute", "ToggleMute"]);
        }
    }
    if app.is_some_and(AppTarget::takes_messages) {
        commands.push("DisplayMessage");
    }
    commands.into_iter().map(str::to_owned).collect()
}

/// The zero id, as Jellyfin writes it for a session of no user.
const NO_ONE: &str = "00000000000000000000000000000000";

/// `GET /Sessions`: the targets the caller's profile sees, as Jellyfin's
/// sessions ([`session_list`]). `ControllableByUserId` (which must be the
/// caller's) leaves out those it can't control; `DeviceId` keeps those of
/// a device.
async fn sessions(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    headers: HeaderMap,
    q: Q,
) -> JfResult<Json<Vec<SessionInfo>>> {
    let controllable = match q.get("ControllableByUserId") {
        Some(user) if parse(user) != Some(caller.token.profile) => return Ok(Json(Vec::new())),
        Some(_) => true,
        None => false,
    };
    let accept_language = headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
    let language = jellyfin.language(accept_language).await;
    // Known by its name from now, if it wasn't, to be listed to itself.
    jellyfin.app_seen(&caller.token, &Client::of(&headers));
    let listing = Listing { controllable, device_id: q.get("DeviceId") };
    Ok(Json(session_list(&jellyfin, &caller.token, &caller.limits.access, language, listing).await?))
}

/// Which sessions a list keeps.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Listing<'a> {
    /// Only those the caller's commands reach.
    pub(crate) controllable: bool,
    /// Only those of this device.
    pub(crate) device_id: Option<&'a str>,
}

/// The profile a session is listed as: its own, else, for a cast device,
/// which is no profile's, the reader's, whose commands reach it.
fn user_of(listed: &targets::Listed, who: Who) -> Option<Uuid> {
    listed.description.profile.or(listed.reachable.then_some(who.profile))
}

/// A profile of `account` as sessions name their user
/// ([`crate::users::user_name`]), looked up once a listing.
async fn user_name_of(
    jellyfin: &Jellyfin,
    names: &mut HashMap<Uuid, Option<String>>,
    account: Uuid,
    profile: Uuid,
) -> JfResult<Option<String>> {
    if let Some(name) = names.get(&profile) {
        return Ok(name.clone());
    }
    let name = jellyfin.inner.accounts.me(account, profile).await?.map(|me| crate::users::user_name(&me).to_owned());
    names.insert(profile, name.clone());
    Ok(name)
}

/// The targets `token`'s profile sees, as Jellyfin's sessions, words in
/// `language`: its account's players (the web client's and Jellyfin apps,
/// this app among them) and the household's cast devices. Another
/// account's are never listed.
pub(crate) async fn session_list(
    jellyfin: &Jellyfin,
    token: &accounts::TokenViewer,
    access: &catalog::Access,
    language: &'static str,
    listing: Listing<'_>,
) -> JfResult<Vec<SessionInfo>> {
    let who = Who { account: token.account, profile: token.profile };
    let listed = jellyfin.targets().list(&who);
    let now = crate::users::iso(jellyfin.inner.context.now_ms());
    let mut names: HashMap<Uuid, Option<String>> = HashMap::new();
    let mut sessions = Vec::with_capacity(listed.len());
    for listed in listed {
        if listing.controllable && !listed.reachable {
            continue;
        }
        let app = (listed.description.kind == TargetKind::JellyfinApp)
            .then(|| jellyfin.apps().by_target(listed.id))
            .flatten();
        let session_device = match (app.as_ref().map(|a| a.app_name()), listed.description.device) {
            (Some(name), _) if !name.device_id.is_empty() => name.device_id,
            (_, Some(device)) => hex(device),
            _ => hex(listed.id),
        };
        if listing.device_id.is_some_and(|d| !d.eq_ignore_ascii_case(&session_device)) {
            continue;
        }
        let user = user_of(&listed, who);
        let user_name = match user {
            Some(profile) => user_name_of(jellyfin, &mut names, who.account, profile).await?,
            None => None,
        };
        // Its session's queue, as its profile sees it: to the profile only
        // (a cast device another profile casts to lists none).
        let playback = &jellyfin.inner.playback;
        let queue = jellyfin
            .targets()
            .session_of(&who, listed.id)
            .filter(|session| playback.queue_owner(*session) == Some(who.profile))
            .map(|session| playback.queue_items(session))
            .unwrap_or_default();
        let seen = Seen { device_id: session_device, user, user_name, language, now: &now, queue };
        sessions.push(session_info(jellyfin, listed, app.as_deref(), seen));
    }
    // The caller's own, as Jellyfin always lists it, though it's no
    // target (it takes no control, or its socket is closed): one its
    // commands don't reach.
    let own = jellyfin.inner.keys.app_target(token.account, token.id);
    let app = jellyfin.apps().target(token.id);
    let device_id = app.as_ref().map(|a| a.app_name().device_id).filter(|d| !d.is_empty());
    let device_id = device_id.unwrap_or_else(|| token.device_id.clone());
    let wanted = !listing.controllable && listing.device_id.is_none_or(|d| d.eq_ignore_ascii_case(&device_id));
    if wanted
        && !sessions.iter().any(|s| s.id == hex(own))
        && let Some(app) = app
    {
        let chosen = jellyfin.app_device_naming(token).await.and_then(|naming| naming.chosen);
        let listed = targets::Listed {
            id: own,
            description: targets::Target::describe(&*app),
            named: false,
            state: TargetState::default(),
            reachable: false,
            used: None,
        }
        .called(chosen);
        let user = user_of(&listed, who);
        let user_name = match user {
            Some(profile) => user_name_of(jellyfin, &mut names, who.account, profile).await?,
            None => None,
        };
        let seen = Seen { device_id, user, user_name, language, now: &now, queue: Default::default() };
        sessions.push(session_info(jellyfin, listed, Some(&app), seen));
    }
    let playing = sessions.iter().filter_map(|s| s.now_playing_item.as_ref().map(|item| item.work)).collect();
    let shown = shown_of(jellyfin, access, playing).await;
    let queued: Vec<Uuid> = sessions.iter().flat_map(|s| s.now_playing_queue.iter().map(|q| q.work)).collect();
    let queued = match jellyfin.inner.catalog.sees_all(access, &queued).await {
        Ok(seen) => seen,
        Err(err) => {
            tracing::warn!("what the sessions' queues hold can't be read, so they're listed empty: {err}");
            HashSet::new()
        }
    };
    for session in &mut sessions {
        hide_unseen(session, &shown, &queued);
    }
    Ok(sessions)
}

/// A session as the caller's profile may see it: what plays, with what's
/// shown of it, when the profile sees it; otherwise playing no item, so
/// the id of a work its limits hide is never listed (nor its pictures,
/// which load by that id). Its queue keeps only the entries the profile
/// sees. `shown` holds only the playing works the profile sees, `queued`
/// only the queued ones.
fn hide_unseen(session: &mut SessionInfo, shown: &HashMap<Uuid, Shown>, queued: &HashSet<Uuid>) {
    match session.now_playing_item.as_mut() {
        Some(item) if shown.contains_key(&item.work) => item.show(shown),
        Some(_) => session.now_playing_item = None,
        None => {}
    }
    session.now_playing_queue.retain(|entry| queued.contains(&entry.work));
    let listed = |id: &String| session.now_playing_queue.iter().any(|entry| &entry.playlist_item_id == id);
    if session.play_state.playlist_item_id.as_ref().is_some_and(|id| !listed(id)) {
        session.play_state.playlist_item_id = None;
    }
}

/// What a session's listing says beside its target.
struct Seen<'a> {
    device_id: String,
    /// The profile it's listed as ([`user_of`]), and its name.
    user: Option<Uuid>,
    user_name: Option<String>,
    language: &'static str,
    now: &'a str,
    /// Its session's queue: the entry playing, and every entry by its id
    /// and work.
    queue: (Option<Uuid>, Vec<(Uuid, Uuid)>),
}

fn session_info(jellyfin: &Jellyfin, listed: targets::Listed, app: Option<&AppTarget>, seen: Seen<'_>) -> SessionInfo {
    let description = &listed.description;
    let state = &listed.state;
    let can = if listed.reachable { description.can.clone() } else { Vec::new() };
    let commands = if listed.reachable { commands_of(&can, description.kind, app) } else { Vec::new() };
    let media_types = if can.contains(&Capability::Play) { vec!["Video".to_owned()] } else { Vec::new() };
    let control = !can.is_empty();
    let name = app.map(AppTarget::app_name);
    let (client, version) = match (&name, description.kind) {
        (Some(name), _) => (name.app.clone(), name.version.clone()),
        (None, TargetKind::Player) => ("Bosh".to_owned(), env!("CARGO_PKG_VERSION").to_owned()),
        (None, TargetKind::GoogleCast) => ("Google Cast".to_owned(), String::new()),
        (None, TargetKind::Airplay) => ("AirPlay".to_owned(), String::new()),
        (None, TargetKind::JellyfinApp) => (String::new(), String::new()),
    };
    let playing = state.work.filter(|_| state.playing != Playing::Idle);
    let user = seen.user;
    SessionInfo {
        play_state: PlayState {
            position_ticks: playing.and(state.position_ms).map(|ms| ms.saturating_mul(TICKS_PER_MS)),
            can_seek: playing.is_some() && can.contains(&Capability::Seek),
            is_paused: state.playing == Playing::Paused,
            is_muted: state.volume.is_some_and(|v| v.muted),
            volume_level: state.volume.map(|v| i64::from(v.level)),
            audio_stream_index: playing.and(state.audio),
            subtitle_stream_index: playing.map(|_| state.subtitles.unwrap_or(-1)),
            media_source_id: None,
            play_method: playing.map(|_| "DirectPlay"),
            playlist_item_id: playing.and(seen.queue.0).map(hex),
            repeat_mode: "RepeatNone",
            playback_order: "Default",
        },
        additional_users: [],
        capabilities: ClientCapabilities {
            playable_media_types: media_types.clone(),
            supported_commands: commands.clone(),
            supports_media_control: control,
            supports_persistent_identifier: true,
        },
        remote_end_point: "",
        playable_media_types: media_types,
        id: hex(listed.id),
        user_id: user.map_or_else(|| NO_ONE.to_owned(), hex),
        user_name: seen.user_name,
        client,
        last_activity_date: seen.now.to_owned(),
        last_playback_check_in: seen.now.to_owned(),
        device_name: description.worded(seen.language),
        device_id: seen.device_id,
        application_version: version,
        now_playing_item: playing.map(|work| NowPlayingItem {
            work,
            name: state.title.clone().unwrap_or_default(),
            server_id: jellyfin.server_id(),
            id: hex(work),
            run_time_ticks: state.duration_ms.map(|ms| ms.saturating_mul(TICKS_PER_MS)),
            production_year: None,
            is_folder: false,
            kind: "Movie",
            media_type: "Video",
            series_id: None,
            series_name: None,
            parent_index_number: None,
            index_number: None,
            index_number_end: None,
            image_tags: BTreeMap::new(),
            backdrop_image_tags: Vec::new(),
            series_primary_image_tag: None,
            parent_backdrop_item_id: None,
            parent_backdrop_image_tags: None,
        }),
        is_active: true,
        supports_media_control: control,
        supports_remote_control: control,
        now_playing_queue: seen
            .queue
            .1
            .iter()
            .map(|(entry, work)| QueueItem { work: *work, id: hex(*work), playlist_item_id: hex(*entry) })
            .collect(),
        has_custom_device_name: listed.named,
        server_id: jellyfin.server_id(),
        supported_commands: commands,
    }
}

/// A session's id in a path: a target's, as `GET /Sessions` gives it.
fn session_id(id: &str) -> JfResult<Uuid> {
    parse(id).ok_or(JfError::NotFound)
}

/// Sends `command` from the caller to the session `id`, as the server's
/// own remote control would; answers as Jellyfin does.
async fn send(jellyfin: &Jellyfin, caller: &Caller, id: Uuid, command: Command) -> JfResult<StatusCode> {
    send_to(jellyfin, caller, id, command).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// As [`send`], with the target's refusal as it came.
async fn send_to(jellyfin: &Jellyfin, caller: &Caller, id: Uuid, command: Command) -> Result<(), TargetError> {
    let who = Who { account: caller.token.account, profile: caller.token.profile };
    // A remote's command is someone there: autoplay's run starts again,
    // as the server's own remote's (before it's sent, while the session it
    // stops or replaces still holds the queue).
    if let Some(session) = jellyfin.targets().session_of(&who, id) {
        jellyfin.inner.playback.queue_touched_session(session);
    }
    jellyfin.targets().send(&who, id, command).await
}

/// A target's refusal as Jellyfin answers it.
fn refused(err: TargetError) -> JfError {
    match err {
        TargetError::NotFound | TargetError::Gone | TargetError::Lost => JfError::NotFound,
        TargetError::OtherProfile | TargetError::Switched => JfError::Forbidden,
        TargetError::NotSupported(_) | TargetError::NotPlayable => JfError::BadRequest("jellyfin.notSupported"),
        TargetError::Said(targets::Refusal::NotFound, _) => JfError::NotFound,
        TargetError::Said(targets::Refusal::NotAllowed, _) => JfError::Forbidden,
        TargetError::Said(targets::Refusal::NotSupported, _) => JfError::BadRequest("jellyfin.notSupported"),
        TargetError::Said(targets::Refusal::TooMany(wait), _) => {
            JfError::TooMany(wait.as_secs().saturating_add(u64::from(wait.subsec_nanos() > 0)).max(1))
        }
        TargetError::Said(_, why) => JfError::Unavailable(why),
        TargetError::Busy => JfError::Unavailable(i18n::Text::new("remote.busy")),
        TargetError::NoAnswer | TargetError::Because(targets::Reason::TooLate) => {
            JfError::Unavailable(i18n::Text::new("remote.noAnswer"))
        }
        TargetError::Because(targets::Reason::NothingPlays) => {
            JfError::Unavailable(i18n::Text::new("remote.reason.nothingPlays"))
        }
        TargetError::Because(targets::Reason::CantNow) | TargetError::Refused | TargetError::Failed(_) => {
            JfError::Unavailable(i18n::Text::new("remote.refused"))
        }
        TargetError::PairingNeeded => JfError::Unavailable(i18n::Text::new("remote.pairingNeeded")),
        TargetError::Unreachable => JfError::Unavailable(i18n::Text::new("remote.castUnreachable")),
    }
}

/// A `PlayCommand` (playback.md#the-queue).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayCommand {
    /// Plays the first title now; the rest go first in Up next.
    Now,
    /// Play next: first in Up next.
    Next,
    /// Add to queue: last in Up next.
    Last,
    /// The queue becomes the titles in a random order, the first playing.
    Shuffle,
}

impl PlayCommand {
    fn of(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "playnow" => Some(Self::Now),
            "playnext" => Some(Self::Next),
            "playlast" => Some(Self::Last),
            "playshuffle" => Some(Self::Shuffle),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Now => "PlayNow",
            Self::Next => "PlayNext",
            Self::Last => "PlayLast",
            Self::Shuffle => "PlayShuffle",
        }
    }
}

/// Titles one `POST /Sessions/{id}/Playing` names at most: as many as the
/// queue takes at once, and with `PlayNow` the one played besides. Those
/// past it are left out.
const PLAY_IDS_AT_MOST: usize = playback::ADD_AT_MOST + 1;

/// `POST /Sessions/{id}/Playing?ItemIds=…&PlayCommand=…&StartIndex=…
/// &StartPositionTicks=…` ([playback.md](../../../specs/playback.md#the-queue)).
/// `PlayNow` plays the title at `StartIndex` and puts those after it first
/// in Up next; `PlayNext` and `PlayLast` add to Up next, to an idle player
/// as a queue its next session takes up; `PlayShuffle` replaces the queue
/// with the titles shuffled and plays the first. A Jellyfin app keeps its
/// own queue: the command goes to it as it came.
async fn play(State(jellyfin): State<Jellyfin>, caller: Caller, Path(id): Path<String>, q: Q) -> JfResult<StatusCode> {
    let id = session_id(&id)?;
    let command = PlayCommand::of(q.get("PlayCommand").unwrap_or("PlayNow"))
        .ok_or(JfError::BadRequest("jellyfin.notSupported"))?;
    let ids = q.list("ItemIds");
    let start = match command {
        PlayCommand::Now => usize::try_from(q.number("StartIndex").unwrap_or(0)).unwrap_or(0),
        _ => 0,
    };
    let first = ids.get(start).and_then(|i| parse(i)).ok_or(JfError::BadRequest("jellyfin.noItem"))?;
    let most = match command {
        PlayCommand::Now => PLAY_IDS_AT_MOST,
        PlayCommand::Next | PlayCommand::Last | PlayCommand::Shuffle => playback::ADD_AT_MOST,
    };
    // A title named twice (a playlist's repeated item) is queued twice.
    let mut works: Vec<Uuid> =
        std::iter::once(first).chain(ids.iter().skip(start + 1).filter_map(|i| parse(i))).take(most).collect();
    let who = Who { account: caller.token.account, profile: caller.token.profile };
    let listed = jellyfin.targets().find(&who, id).ok_or(JfError::NotFound)?;
    if !listed.reachable {
        return Err(JfError::Forbidden);
    }
    let app = jellyfin.apps().by_target(id);
    if let Some(app) = app {
        return app_play(&jellyfin, &caller, &app, command, works, &q).await;
    }
    let playback = &jellyfin.inner.playback;
    let session = jellyfin.targets().session_of(&who, id);
    // Another profile's queue (a cast device it casts to) isn't this one's
    // to change; playing now replaces what plays, as it always has, with
    // a queue of the caller's own.
    let others = session.is_some_and(|s| playback.queue_owner(s).is_some_and(|owner| owner != caller.token.profile));
    if others && command != PlayCommand::Now {
        return Err(JfError::Forbidden);
    }
    let session = session.filter(|_| !others);
    let device = listed.description.device;
    let changer = playback::Changer::Own { device: device_name(&caller.token) };
    let access = &caller.limits.access;
    let name = device_name(&caller.token);
    // What the queue was given before Play is sent, taken out again if it
    // can't be.
    let mut undo = Vec::new();
    let (play, rest) = match command {
        PlayCommand::Next | PlayCommand::Last => {
            let at = if command == PlayCommand::Next { playback::At::Next } else { playback::At::Last };
            match (session, device) {
                (Some(session), _) => playback.queue_add(session, &changer, &works, at).await.map(drop),
                (None, Some(device)) => playback
                    .queue_for_device(caller.token.profile, device, &name, &works, access.clone(), at)
                    .await
                    .map(drop),
                (None, None) => return Err(JfError::Unavailable(i18n::Text::new("remote.reason.nothingPlays"))),
            }
            .map_err(queue_refused)?;
            return Ok(StatusCode::NO_CONTENT);
        }
        // Played shuffled: the titles as Add to queue takes them (a
        // playlist's items, a season's episodes), in a random order.
        PlayCommand::Shuffle => match (session, device) {
            (Some(session), _) => {
                let (first, replaced) =
                    playback.queue_replace_shuffled(session, &changer, &works).await.map_err(queue_refused)?;
                undo.push(replaced);
                (first, Vec::new())
            }
            (None, Some(device)) => {
                let (first, replaced) = playback
                    .queue_shuffled_for_device(caller.token.profile, device, &name, &works, access.clone())
                    .await
                    .map_err(queue_refused)?;
                undo.push(replaced);
                (first, Vec::new())
            }
            (None, None) => {
                let mut shuffled = playback
                    .queue_shuffled(caller.token.profile, &works, access.clone())
                    .await
                    .map_err(queue_refused)?;
                (shuffled.remove(0), shuffled)
            }
        },
        PlayCommand::Now => (works.remove(0), works),
    };
    let seen = jellyfin.inner.catalog.sees(access, play).await;
    if !matches!(seen, Ok(true)) {
        undo.into_iter().for_each(|u| playback.queue_undo(u));
        return Err(seen.err().map_or(JfError::NotFound, JfError::from));
    }
    // The rest go first in Up next before the first plays: the session
    // that plays it takes the queue of the one it replaces, or the one of
    // its kind kept for its device. A cast device, idle, has neither: its
    // are added once it plays.
    let holds_queue = session.is_some() || device.is_some();
    let queued = !rest.is_empty() && holds_queue;
    if queued {
        let staged = match (session, device) {
            (Some(session), _) => playback.queue_to_follow(session, &changer, &rest).await,
            (None, Some(device)) => {
                let at = playback::At::Next;
                playback.queue_for_device(caller.token.profile, device, &name, &rest, access.clone(), at).await
            }
            (None, None) => Ok(playback::QueueUndo::default()),
        };
        // The title asked for plays all the same.
        match staged {
            Ok(staged) => undo.push(staged),
            Err(err) => tracing::debug!("titles after the one played aren't queued: {err}"),
        }
    }
    let shuffled = command == PlayCommand::Shuffle;
    let command = match play_command(&jellyfin, &caller, command, play, &q).await {
        Ok(command) => command,
        Err(err) => {
            undo.into_iter().for_each(|u| playback.queue_undo(u));
            return Err(err);
        }
    };
    if let Err(err) = send_to(&jellyfin, &caller, id, command).await {
        // A player that didn't answer in time, or went or switched profile
        // after it was given it, may have played it: what's queued stays
        // for it, said when it's picked up. One that went before it was
        // given it didn't.
        if err.maybe_done() {
            undo.into_iter().for_each(|u| playback.queue_unanswered(u));
        } else {
            undo.into_iter().for_each(|u| playback.queue_undo(u));
        }
        return Err(refused(err));
    }
    // A list played shuffled is one though nothing in it follows the first.
    if !holds_queue
        && (shuffled || !rest.is_empty())
        && let Some(session) = jellyfin.targets().session_of(&who, id)
        && playback.queue_owner(session) == Some(caller.token.profile)
    {
        let followed = match shuffled {
            true => playback.queue_shuffled_after(session, &changer, &rest).await,
            false => playback.queue_to_follow(session, &changer, &rest).await.map(drop),
        };
        if let Err(err) = followed {
            tracing::debug!("titles after the one cast aren't queued: {err}");
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The command that plays `play` as `command` asked: a `PlayNow`'s copy,
/// start, and tracks as the request names them.
async fn play_command(
    jellyfin: &Jellyfin,
    caller: &Caller,
    command: PlayCommand,
    play: Uuid,
    q: &Q,
) -> JfResult<Command> {
    let access = &caller.limits.access;
    let copy = match q.get("MediaSourceId").filter(|_| command == PlayCommand::Now) {
        Some(source) => crate::play::copy_named(jellyfin, &caller.token, play, source).await?,
        None => None,
    };
    let title = jellyfin.inner.catalog.work_to_play(access, play).await?.map(|found| found.title);
    let now = command == PlayCommand::Now;
    let command = Command::Play {
        work: play,
        start_ms: q.number("StartPositionTicks").filter(|_| now).map(|t| (t / TICKS_PER_MS).max(0)),
        title,
        copy,
        audio: q.number("AudioStreamIndex").filter(|_| now),
        subtitles: q.number("SubtitleStreamIndex").filter(|_| now).map(|i| (i >= 0).then_some(i)),
        queue_from: None,
        from: None,
        // Queued by the caller, as added by the app that asked.
        then: None,
    };
    Ok(command)
}

/// The name a controlling app's additions are shown with: its device's,
/// else the app's.
fn device_name(token: &accounts::TokenViewer) -> String {
    if token.device.trim().is_empty() { token.app.clone() } else { token.device.clone() }
}

/// A play command to a Jellyfin app, which keeps its own queue: `Play`
/// with the `PlayCommand` it came with, and the titles its profile sees.
/// Queueing goes only to an app that listed `PlayNext`: what it didn't say
/// it takes is refused rather than sent to be ignored.
async fn app_play(
    jellyfin: &Jellyfin,
    caller: &Caller,
    app: &AppTarget,
    command: PlayCommand,
    mut works: Vec<Uuid>,
    q: &Q,
) -> JfResult<StatusCode> {
    let now = command == PlayCommand::Now;
    if !now && !app.supports("PlayNext") {
        return Err(JfError::BadRequest("jellyfin.notSupported"));
    }
    let work = works.remove(0);
    let copy = match q.get("MediaSourceId").filter(|_| now) {
        Some(source) => crate::play::copy_named(jellyfin, &caller.token, work, source).await?,
        None => None,
    };
    let play = Play {
        work,
        start_ms: q.number("StartPositionTicks").filter(|_| now).map(|t| (t / TICKS_PER_MS).max(0)),
        copy,
        audio: q.number("AudioStreamIndex").filter(|_| now),
        subtitles: q.number("SubtitleStreamIndex").filter(|_| now).map(|i| (i >= 0).then_some(i)),
        by: caller.token.profile,
        then: works,
        from: None,
        command,
    };
    let message = play_message(jellyfin, app, play).await.map_err(refused)?;
    app.pass(vec![message]).map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// A queue's refusal as Jellyfin answers it.
fn queue_refused(err: playback::QueueError) -> JfError {
    use playback::QueueError;
    match err {
        QueueError::NotFound | QueueError::Gone => JfError::NotFound,
        QueueError::NotAllowed => JfError::Forbidden,
        QueueError::HeldByApp => JfError::BadRequest("queue.heldByApp"),
        QueueError::NotQueueable => JfError::BadRequest("queue.notQueueable"),
        QueueError::Kind => JfError::BadRequest("queue.kind"),
        QueueError::Full => JfError::BadRequest("jellyfin.queueFull"),
        QueueError::Conflict(_) => JfError::BadRequest("queue.changed"),
        QueueError::TooMany => JfError::TooMany(1),
        QueueError::LimitsUnreadable(err) => {
            tracing::warn!("a queue can't be checked against its profile's limits: {err}");
            JfError::Unavailable("queue.limitsUnreadable".into())
        }
        QueueError::Catalog(err) => {
            tracing::error!("a queue can't be read: {err}");
            JfError::Internal
        }
    }
}

/// `POST /Sessions/{id}/Playing/{command}`, a `PlaystateCommand`:
/// `Pause`, `Unpause`, `PlayPause`, `Stop`, `Seek` (with
/// `SeekPositionTicks`), `NextTrack`, `PreviousTrack`, `Rewind` and
/// `FastForward`.
async fn playstate(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((id, command)): Path<(String, String)>,
    q: Q,
) -> JfResult<StatusCode> {
    let id = session_id(&id)?;
    let command = playstate_command(&jellyfin, &caller, id, &command, q.number("SeekPositionTicks"))?;
    send(&jellyfin, &caller, id, command).await
}

/// How far `Rewind` and `FastForward` move.
const SKIP_MS: i64 = 10_000;

/// A `PlaystateCommand` as a target's command; those that move from where
/// it is now (`PlayPause`, `Rewind`, `FastForward`) as it says it is.
fn playstate_command(
    jellyfin: &Jellyfin,
    caller: &Caller,
    id: Uuid,
    command: &str,
    seek_ticks: Option<i64>,
) -> JfResult<Command> {
    let state = || {
        let who = Who { account: caller.token.account, profile: caller.token.profile };
        jellyfin.targets().find(&who, id).map(|l| l.state).unwrap_or_default()
    };
    Ok(match command {
        "pause" => Command::Pause,
        "unpause" => Command::Resume,
        "playpause" => {
            if state().playing == Playing::Paused {
                Command::Resume
            } else {
                Command::Pause
            }
        }
        "stop" => Command::Stop,
        "seek" => {
            Command::Seek { position_ms: seek_ticks.ok_or(JfError::BadRequest("jellyfin.noPosition"))? / TICKS_PER_MS }
        }
        "nexttrack" => Command::Next,
        "previoustrack" => Command::Previous,
        "rewind" | "fastforward" => {
            let at = state().position_ms.ok_or(JfError::BadRequest("jellyfin.noPosition"))?;
            let by = if command == "rewind" { -SKIP_MS } else { SKIP_MS };
            Command::Seek { position_ms: at.saturating_add(by).max(0) }
        }
        _ => return Err(JfError::BadRequest("jellyfin.notSupported")),
    })
}

/// `POST /Sessions/{id}/Command`, with a `GeneralCommand` (`Name`,
/// `Arguments`).
async fn general_command_route(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    body: Body,
) -> JfResult<StatusCode> {
    let id = session_id(&id)?;
    let name = body.str("Name").ok_or(JfError::BadRequest("jellyfin.notSupported"))?.to_ascii_lowercase();
    let arguments = body.get("Arguments").cloned().unwrap_or(Value::Null);
    run_general(&jellyfin, &caller, id, &name, &arguments).await
}

/// `POST /Sessions/{id}/Command/{command}`: a `GeneralCommandType` without
/// arguments.
async fn named_command(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((id, command)): Path<(String, String)>,
) -> JfResult<StatusCode> {
    let id = session_id(&id)?;
    run_general(&jellyfin, &caller, id, &command, &Value::Null).await
}

/// An argument of a general command, a number sent as text or as one.
fn argument(arguments: &Value, name: &str) -> Option<i64> {
    field(arguments, name).and_then(|v| v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())))
}

/// A general command, its name lowercase, as a target's command;
/// `DisplayMessage` shown where it can be.
async fn run_general(
    jellyfin: &Jellyfin,
    caller: &Caller,
    id: Uuid,
    name: &str,
    arguments: &Value,
) -> JfResult<StatusCode> {
    let volume = || {
        let who = Who { account: caller.token.account, profile: caller.token.profile };
        jellyfin.targets().find(&who, id).and_then(|l| l.state.volume)
    };
    let command = match name {
        "setvolume" => {
            let level = argument(arguments, "Volume").ok_or(JfError::BadRequest("jellyfin.noVolume"))?;
            Command::Volume { level: Some(u8::try_from(level.clamp(0, 100)).unwrap_or(100)), muted: None }
        }
        "volumeup" | "volumedown" => {
            let at = volume().map_or(50, |v| v.level);
            let level =
                if name == "volumeup" { at.saturating_add(VOLUME_STEP) } else { at.saturating_sub(VOLUME_STEP) };
            Command::Volume { level: Some(level.min(100)), muted: None }
        }
        "mute" => Command::Volume { level: None, muted: Some(true) },
        "unmute" => Command::Volume { level: None, muted: Some(false) },
        "togglemute" => Command::Volume { level: None, muted: Some(!volume().is_some_and(|v| v.muted)) },
        "setaudiostreamindex" => Command::Tracks {
            audio: Some(argument(arguments, "Index").ok_or(JfError::BadRequest("jellyfin.noIndex"))?),
            subtitles: None,
        },
        "setsubtitlestreamindex" => {
            let index = argument(arguments, "Index").ok_or(JfError::BadRequest("jellyfin.noIndex"))?;
            Command::Tracks { audio: None, subtitles: Some((index >= 0).then_some(index)) }
        }
        "displaymessage" => {
            let text = |name: &str| field(arguments, name).and_then(Value::as_str).unwrap_or_default().to_owned();
            return show(jellyfin, caller, id, &text("Header"), &text("Text"), argument(arguments, "TimeoutMs"));
        }
        _ => return Err(JfError::BadRequest("jellyfin.notSupported")),
    };
    send(jellyfin, caller, id, command).await
}

/// `POST /Sessions/{id}/Message`, with `Header`, `Text` and `TimeoutMs`:
/// shown on a Jellyfin app of the caller's profile; the server's own
/// players and cast devices don't show messages.
async fn message(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    body: Body,
) -> JfResult<StatusCode> {
    let id = session_id(&id)?;
    let header = body.str("Header").unwrap_or_default().to_owned();
    let text = body.str("Text").unwrap_or_default().to_owned();
    show(&jellyfin, &caller, id, &header, &text, body.number("TimeoutMs"))
}

/// Shows a message on the session `id`, by the targets' rules for who
/// reaches it.
fn show(
    jellyfin: &Jellyfin,
    caller: &Caller,
    id: Uuid,
    header: &str,
    text: &str,
    timeout_ms: Option<i64>,
) -> JfResult<StatusCode> {
    let who = Who { account: caller.token.account, profile: caller.token.profile };
    let listed = jellyfin.targets().find(&who, id).ok_or(JfError::NotFound)?;
    if !listed.reachable {
        return Err(JfError::Forbidden);
    }
    let target = jellyfin.apps().by_target(id).filter(|t| t.takes_messages());
    let target = target.ok_or(JfError::BadRequest("jellyfin.notSupported"))?;
    let clean = |text: &str, most: usize| -> String {
        text.chars().filter(|c| !c.is_control() || *c == '\n').take(most).collect::<String>().trim().to_owned()
    };
    let timeout_ms = timeout_ms.map(|ms| ms.clamp(0, MESSAGE_SHOWN_AT_MOST_MS));
    target.show(&clean(header, targets::TEXT_AT_MOST), &clean(text, MESSAGE_AT_MOST), timeout_ms).map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_on_a_tv_where_it_or_its_device_says_so() {
        let on_tv =
            |app: &str, device: &str| AppName { app: app.into(), device: device.into(), ..AppName::default() }.on_tv();
        assert!(on_tv("Swiftfin tvOS", "Living room"));
        assert!(on_tv("Android TV", "Shield"));
        assert!(on_tv("Moonfin", "Apple TV"));
        assert!(on_tv("Jellyfin for WebOS", "LG"));
        assert!(on_tv("Moonfin", "AppleTV14,1"));
        assert!(on_tv("Moonfin AppleTV", "Living room"));
        assert!(!on_tv("Moonfin", "TV room iPhone"));
        assert!(!on_tv("Swiftfin iOS", "iPhone"));
        assert!(!on_tv("Swiftfin iOS", "TV room phone"), "the app's own word goes first");
        assert!(!on_tv("Moonfin", "Pixel"));
        assert!(!on_tv("Moonfin", "Tvs"), "a word of its own");
        assert!(!on_tv("", ""));
    }

    #[test]
    fn a_lists_titles_after_one_played_are_those_after_its_place() {
        let [a, b, c] = [Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3)];
        let list = [a, b, a, c];
        // From its place, when that's it; else from its first.
        assert_eq!(after_in_list(&list, a, Some(2)), [c]);
        assert_eq!(after_in_list(&list, a, Some(1)), [b, a, c]);
        assert_eq!(after_in_list(&list, a, None), [b, a, c]);
        assert_eq!(after_in_list(&list, c, Some(9)), Vec::<Uuid>::new());
        assert_eq!(after_in_list(&list, Uuid::from_u128(4), None), Vec::<Uuid>::new());
    }

    #[test]
    fn what_an_app_can_do_is_what_it_said() {
        // Swiftfin's, as query parameters repeated.
        let q = Q::from_pairs(&[
            ("playableMediaTypes", "Video"),
            ("supportedCommands", "PlayState"),
            ("supportedCommands", "SetAudioStreamIndex,SetSubtitleStreamIndex"),
            ("supportsMediaControl", "true"),
        ]);
        let swiftfin = Capabilities::of_query(&q);
        assert!(swiftfin.media_control);
        assert_eq!(
            swiftfin.can(),
            [
                Capability::Play,
                Capability::Pause,
                Capability::Seek,
                Capability::Next,
                Capability::Previous,
                Capability::Tracks,
                Capability::Stop
            ]
        );
        // Moonfin's, as a body, its keys in any case.
        let body = Body(json!({
            "playableMediaTypes": ["Audio"],
            "SupportsMediaControl": true,
            "SupportedCommands": ["SetVolume", "Mute", "setvolume", "Not a name!", "x".repeat(NAME_AT_MOST + 1)],
        }));
        let moonfin = Capabilities::of_body(&body);
        assert_eq!(moonfin.commands, ["SetVolume", "Mute"], "names once each, and only names");
        assert!(!moonfin.can().contains(&Capability::Play), "no video");
        assert!(moonfin.can().contains(&Capability::Volume));
        assert!(!Capabilities::of_body(&Body(json!({}))).media_control);
    }

    #[test]
    fn a_report_that_came_late_is_let_be() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let progress = |work, position_ms| {
            AppReported::Progress(AppReport {
                work,
                position_ms,
                paused: false,
                volume: None,
                audio: None,
                subtitles: None,
            })
        };
        let mut plays = Plays::default();
        plays.started(a);
        assert!(plays.would_take(&progress(a, 10)));
        // On to B without a start the server took: its progress is taken.
        assert!(plays.would_take(&progress(b, 0)));
        plays.started(b);
        assert!(!plays.would_take(&progress(a, 20)), "A was replaced");
        assert!(!plays.would_take(&AppReported::Stopped(a, Some(20))), "A was replaced");
        assert!(plays.would_take(&AppReported::Stopped(b, Some(500))));
        plays.stopped(b, Some(500));
        assert!(!plays.would_take(&progress(b, 400)), "from before B stopped");
        assert!(plays.would_take(&progress(b, 510)), "B restarted, as on a change of version");
        plays.stopped(a, None);
        assert!(!plays.would_take(&progress(a, 9_000)), "stopped where it didn't say");
        plays.started(a);
        assert!(plays.would_take(&progress(a, 0)), "a start is always taken, and what it started");
    }

    #[test]
    fn reports_naming_their_play_are_ordered_by_it() {
        let mut plays = Plays::default();
        assert!(plays.in_order(Some(2), true), "B's start");
        assert!(!plays.in_order(Some(1), true), "A's start, come late");
        assert!(!plays.in_order(Some(1), false), "A's progress, come late");
        assert!(plays.in_order(Some(2), false), "B's progress");
        assert!(plays.in_order(None, false), "naming no play known: judged as before");
        assert!(plays.in_order(Some(3), true), "C's start");
        assert!(!plays.in_order(Some(2), false), "B's progress, come late");
    }

    #[test]
    fn capabilities_are_kept_with_the_sign_in() {
        let said = Capabilities::bounded(true, vec!["SetVolume".into(), "Mute".into()], vec!["Video".into()]);
        let json = serde_json::to_string(&said).unwrap();
        assert_eq!(Capabilities::kept(Some(&json)), Some(said));
        assert_eq!(Capabilities::kept(Some("not json")), None);
        assert_eq!(Capabilities::kept(None), None);
        let long = serde_json::json!({ "media_control": true, "commands": ["Not a name!"], "media_types": [] });
        assert_eq!(
            Capabilities::kept(Some(&long.to_string())).unwrap().commands,
            Vec::<String>::new(),
            "bounded again"
        );
    }

    #[test]
    fn a_session_lists_only_commands_jellyfin_has() {
        let all = [Capability::Tracks, Capability::Volume, Capability::Pause];
        assert_eq!(
            commands_of(&all, TargetKind::Player, None),
            [
                "SetAudioStreamIndex",
                "SetSubtitleStreamIndex",
                "SetVolume",
                "VolumeUp",
                "VolumeDown",
                "Mute",
                "Unmute",
                "ToggleMute"
            ]
        );
        assert!(commands_of(&[Capability::Pause], TargetKind::Player, None).is_empty());
        let cast = commands_of(&all, TargetKind::GoogleCast, None);
        assert!(!cast.iter().any(|c| c.contains("Mute")), "a Google Cast device can't be muted: {cast:?}");
    }

    #[test]
    fn a_targets_refusal_is_answered_as_jellyfin_answers() {
        assert!(matches!(refused(TargetError::NotFound), JfError::NotFound));
        assert!(matches!(refused(TargetError::OtherProfile), JfError::Forbidden));
        assert!(matches!(refused(TargetError::NotSupported(Capability::Volume)), JfError::BadRequest(_)));
        assert!(matches!(refused(TargetError::Busy), JfError::Unavailable(_)));
        let wait = std::time::Duration::from_millis(1500);
        let said = TargetError::Said(targets::Refusal::TooMany(wait), i18n::Text::new("remote.busy"));
        assert!(matches!(refused(said), JfError::TooMany(2)));
    }
}
