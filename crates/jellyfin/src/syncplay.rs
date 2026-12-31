//! SyncPlay joins an existing Bosh play. A token can have several
//! sockets for remote control, but only one can identify a local player.

mod events;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use accounts::TokenViewer;
use axum::extract::{Path, State};
use axum::http::{StatusCode, Uri};
use axum::{Json, Router};
use serde_json::{Value, json};
use targets::joining::{Connection, Current, Error, Feedback, Joining, Membership};
use targets::{Command, SyncMode};
use tokio::sync::watch;
use uuid::Uuid;

use crate::client::Body;
use crate::erased::{get, post};
use crate::ids::{hex, parse};
use crate::items::TICKS_PER_MS;
use crate::sessions::Outbox;
use crate::users::iso;
use crate::{Caller, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new()
        .route("/getutctime", get(time))
        .route("/syncplay/list", get(list))
        .route("/syncplay/{id}", get(group))
        .route("/syncplay/join", post(action))
        .route("/syncplay/ping", post(action))
        .route("/syncplay/ready", post(action))
        .route("/syncplay/buffering", post(action))
        .route("/syncplay/setignorewait", post(action))
        .route("/syncplay/pause", post(action))
        .route("/syncplay/unpause", post(action))
        .route("/syncplay/seek", post(action))
        .route("/syncplay/nextitem", post(action))
        .route("/syncplay/previousitem", post(action))
        .route("/syncplay/leave", post(action))
        .route("/syncplay/stop", post(action))
}

#[derive(Default)]
pub(super) struct Players {
    joining: OnceLock<Arc<dyn Joining>>,
    sockets: Mutex<HashMap<Uuid, Vec<Arc<Player>>>>,
}

impl Jellyfin {
    pub fn with_joining(self, joining: Arc<dyn Joining>) -> Self {
        let _ = self.inner.syncplay.joining.set(joining);
        self
    }
}

struct Sent {
    work: Option<Uuid>,
    instructed: i64,
    entry: Uuid,
    revision: u64,
    group_mode: SyncMode,
    suspended: bool,
}

struct Loaded {
    copy: Uuid,
    ticket: Uuid,
    session: Uuid,
    id: String,
}

struct Binding {
    member: Membership,
    name: String,
    participant: String,
    sent: Option<Sent>,
    // Unused stream ids by copy, only for this queue entry.
    previews: HashMap<Uuid, VecDeque<String>>,
    loaded: Option<Loaded>,
    resume: bool,
}

pub(super) struct Player {
    connection: Connection,
    joining: Arc<dyn Joining>,
    raw: Weak<str>,
    outbox: Outbox,
    binding: Mutex<Option<Binding>>,
    last_update: Mutex<i64>,
    gate: tokio::sync::Mutex<()>,
    retry_pending: Arc<std::sync::atomic::AtomicBool>,
}

pub(super) struct Open {
    pub player: Arc<Player>,
    pub changed: watch::Receiver<()>,
    jellyfin: Jellyfin,
}

impl Drop for Open {
    fn drop(&mut self) {
        let mut sockets = self.jellyfin.inner.syncplay.sockets();
        let id = self.player.connection.sign_in;
        if let Some(tabs) = sockets.get_mut(&id) {
            tabs.retain(|p| !Arc::ptr_eq(p, &self.player));
            if tabs.is_empty() {
                sockets.remove(&id);
            }
        }
        self.player.leave(&self.jellyfin, None, false);
    }
}

fn connection(j: &Jellyfin, token: &TokenViewer) -> (Connection, watch::Receiver<()>) {
    let (changed, receive) = watch::channel(());
    let who = targets::Who { account: token.account, profile: token.profile };
    let device = j.inner.keys.device(token.id, &token.device_id);
    // Web 12.4 on Chrome can spend over 500 ms loading the first frame.
    // Give it time to load without a second seek. After a hold, Ready
    // precedes sustained motion by about 40 ms. First loads vary too
    // much to advance the release.
    let (extra_prepare_ms, resume_ms) =
        if token.app == "Jellyfin Web" && token.version.starts_with("12.4.") && token.device == "Chrome" {
            (250, 35)
        } else {
            (0, 0)
        };
    (Connection { who, sign_in: token.id, device, changed, extra_prepare_ms, resume_ms }, receive)
}

impl Players {
    pub(super) fn enabled(&self) -> bool {
        self.joining.get().is_some()
    }

    fn sockets(&self) -> MutexGuard<'_, HashMap<Uuid, Vec<Arc<Player>>>> {
        self.sockets.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn open(&self, j: &Jellyfin, token: &TokenViewer, raw: Weak<str>, outbox: Outbox) -> Option<Open> {
        let joining = self.joining.get()?.clone();
        let (connection, changed) = connection(j, token);
        let player = Arc::new(Player {
            connection,
            joining,
            raw,
            outbox,
            binding: Mutex::default(),
            last_update: Mutex::default(),
            gate: Default::default(),
            retry_pending: Default::default(),
        });
        let mut sockets = self.sockets();
        let tabs = sockets.entry(token.id).or_default();
        for tab in tabs.iter() {
            tab.leave(j, None, true);
        }
        tabs.push(player.clone());
        player.notice(j, "NotInGroup");
        Some(Open { player, changed, jellyfin: j.clone() })
    }

    fn single(&self, id: Uuid) -> Option<Arc<Player>> {
        match self.sockets().get(&id)?.as_slice() {
            [p] => Some(p.clone()),
            _ => None,
        }
    }

    pub(super) fn bound(&self, id: Uuid) -> Option<Arc<Player>> {
        self.single(id).filter(|p| p.binding().is_some())
    }
}

fn error(err: Error) -> JfError {
    match err {
        Error::NotFound => JfError::NotFound,
        Error::Changed => JfError::Conflict,
        Error::Unavailable => JfError::Internal,
    }
}

impl Player {
    pub(super) fn wake(&self) {
        self.connection.changed.send_replace(());
    }

    fn binding(&self) -> MutexGuard<'_, Option<Binding>> {
        self.binding.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn leave(&self, j: &Jellyfin, expected: Option<Membership>, tell: bool) {
        if let Some(b) = self.binding().take_if(|b| expected.is_none_or(|m| b.member == m)) {
            self.joining.leave(&self.connection, b.member);
            if tell {
                self.left(j, &b);
            }
        }
    }

    async fn authenticated(&self, j: &Jellyfin) -> JfResult<()> {
        let raw = self.raw.upgrade().ok_or(JfError::Unauthorized)?;
        let c = &self.connection;
        if j.inner.accounts.jellyfin_token_checked(&raw).await?.is_some_and(|t| {
            t.id == c.sign_in
                && t.account == c.who.account
                && t.profile == c.who.profile
                && j.inner.keys.device(t.id, &t.device_id) == c.device
        }) {
            Ok(())
        } else {
            Err(JfError::Unauthorized)
        }
    }

    pub(super) async fn current(&self, j: &Jellyfin) -> JfResult<(Membership, Current)> {
        let member = self.binding().as_ref().ok_or(JfError::NotFound)?.member;
        self.authenticated(j).await?;
        match self.joining.current(&self.connection, member).await {
            Ok(plan) if self.binding().as_ref().is_some_and(|b| b.member == member) => Ok((member, plan)),
            Ok(_) => Err(JfError::Conflict),
            Err(e) => {
                if e == Error::NotFound {
                    self.release(j, member);
                }
                Err(error(e))
            }
        }
    }

    pub(super) fn release(&self, j: &Jellyfin, member: Membership) {
        self.leave(j, Some(member), true);
    }

    async fn join(&self, j: &Jellyfin, token: &TokenViewer, id: Uuid) -> JfResult<()> {
        let c = &self.connection;
        self.authenticated(j).await?;
        let previous = self.binding().as_ref().map(|b| b.member);
        if let Some(previous) = previous {
            let member = self.joining.join(c, id).await.map_err(error)?;
            if member != previous || self.binding().as_ref().is_none_or(|b| b.member != member) {
                self.joining.leave(c, member);
                return Err(JfError::Conflict);
            }
            return Ok(());
        }
        let participant = participant(j, token).await?;
        let name = self
            .joining
            .list(c)
            .await
            .map_err(error)?
            .into_iter()
            .find(|o| o.id == id)
            .map(|o| o.name)
            .unwrap_or_else(|| i18n::Text::new("remote.player").render(i18n::ENGLISH));
        let member = self.joining.join(c, id).await.map_err(error)?;
        let sockets = j.inner.syncplay.sockets();
        if !matches!(sockets.get(&token.id).map(Vec::as_slice), Some([p]) if std::ptr::eq(p.as_ref(), self)) {
            self.joining.leave(c, member);
            return Err(JfError::Conflict);
        }
        *self.binding() = Some(Binding {
            member,
            name,
            participant,
            sent: None,
            previews: HashMap::new(),
            loaded: None,
            resume: false,
        });
        self.wake();
        Ok(())
    }

    pub(super) async fn feedback(&self, member: Membership, plan: &Current, report: Feedback) -> JfResult<()> {
        self.joining.feedback(&self.connection, member, plan, report).await.map_err(error)
    }

    // Web reads the item before PlaybackInfo and keeps it for both
    // retries (first without video copy, then without audio copy).
    // Advertise three distinct ids so a late report still names only
    // its own stream. A fresh item read replenishes the list.
    pub(super) fn preview_sources(&self, j: &Jellyfin, work: Uuid, copy: Uuid) -> Vec<String> {
        let mut binding = self.binding();
        let Some(b) = binding.as_mut().filter(|b| b.sent.as_ref().is_some_and(|s| s.work == Some(work))) else {
            return vec![];
        };
        let active = b
            .loaded
            .as_ref()
            .filter(|l| l.copy == copy && j.inner.playback.reserved_session(l.ticket) == Some(Some(l.session)));
        let pending = b.previews.entry(copy).or_default();
        let count = if active.is_some() { 2 } else { 3 };
        pending.resize_with(count, || crate::play::joined_id(j));
        let mut ids = Vec::from(pending.clone());
        if let Some(loaded) = active {
            ids.push(loaded.id.clone());
        }
        ids
    }

    pub(super) fn loaded_source(
        &self,
        j: &Jellyfin,
        member: Membership,
        current: &Current,
        played: &playback::Played,
    ) -> Option<String> {
        let ticket = current.plan.ticket?;
        let mut binding = self.binding();
        let b = binding
            .as_mut()
            .filter(|b| b.member == member && b.sent.as_ref().is_some_and(|s| s.entry == current.entry))?;
        // Use the oldest first. Another item read can append ids
        // between retries while Web still holds the original list.
        let id =
            b.previews.get_mut(&played.copy).and_then(VecDeque::pop_front).unwrap_or_else(|| crate::play::joined_id(j));
        b.loaded = Some(Loaded { copy: played.copy, ticket, session: played.session, id: id.clone() });
        Some(id)
    }

    pub(super) fn published(&self, member: Membership, entry: Uuid) -> bool {
        self.binding().as_ref().is_some_and(|b| b.member == member && b.sent.as_ref().is_some_and(|s| s.entry == entry))
    }

    pub(super) fn sent(&self, m: Membership, current: &Current) -> bool {
        self.binding().as_ref().is_some_and(|b| {
            b.member == m
                && b.sent.as_ref().is_some_and(|s| s.entry == current.entry && s.revision == current.plan.revision)
        })
    }
}

async fn participant(j: &Jellyfin, token: &TokenViewer) -> JfResult<String> {
    let me = crate::users::me_of(j, token).await?;
    Ok(crate::users::user_name(&me).to_owned())
}

async fn summaries(j: &Jellyfin, caller: &Caller, group: Option<Uuid>) -> JfResult<Vec<Value>> {
    let players = &j.inner.syncplay;
    let Some(joining) = players.joining.get() else { return Ok(vec![]) };
    let token = &caller.token;
    if !caller.same_device {
        return Err(JfError::Forbidden);
    }
    if let Some(p) = players.bound(token.id) {
        let (member, current) = p.current(j).await?;
        if group.is_some_and(|id| id != member.offer) {
            return Ok(vec![]);
        }
        let binding = p.binding();
        let b = binding.as_ref().filter(|b| b.member == member).ok_or(JfError::NotFound)?;
        return Ok(vec![events::summary(j, member.offer, &b.name, &b.participant, current.group_mode)]);
    }
    let (c, _receiver) = connection(j, token);
    let name = participant(j, token).await?;
    Ok(joining
        .list(&c)
        .await
        .map_err(error)?
        .into_iter()
        .filter(|o| group.is_none_or(|id| o.id == id))
        .map(|o| events::summary(j, o.id, &o.name, &name, SyncMode::Play))
        .collect())
}

async fn list(State(j): State<Jellyfin>, caller: Caller) -> JfResult<Json<Vec<Value>>> {
    Ok(Json(summaries(&j, &caller, None).await?))
}

async fn group(State(j): State<Jellyfin>, caller: Caller, Path(id): Path<String>) -> JfResult<Json<Value>> {
    let id = parse(&id).ok_or(JfError::NotFound)?;
    summaries(&j, &caller, Some(id)).await?.pop().map(Json).ok_or(JfError::NotFound)
}

// Extract before Caller so token lookup time is part of server processing.
struct Received(i64);

impl axum::extract::FromRequestParts<Jellyfin> for Received {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(_: &mut axum::http::request::Parts, j: &Jellyfin) -> Result<Self, Self::Rejection> {
        Ok(Self(j.inner.context.now_ms()))
    }
}

async fn time(State(j): State<Jellyfin>, received: Received, _caller: Caller) -> Json<Value> {
    let clock = &j.inner.context;
    Json(json!({"RequestReceptionTime": iso(received.0), "ResponseTransmissionTime": iso(clock.now_ms())}))
}

pub(super) fn position(body: &Body) -> JfResult<i64> {
    body.number("PositionTicks")
        .filter(|t| *t >= 0)
        .map(|t| t / TICKS_PER_MS)
        .ok_or(JfError::Validation(&["PositionTicks"]))
}

fn differs(body: &Body, key: &str, id: Uuid) -> bool {
    body.get(key).is_some() && body.str(key).and_then(parse) != Some(id)
}

async fn action(State(j): State<Jellyfin>, caller: Caller, uri: Uri, body: Body) -> JfResult<StatusCode> {
    let op = uri.path().rsplit('/').next().ok_or(JfError::NotFound)?;
    let token = &caller.token;
    if caller.receiver || !caller.same_device {
        return Err(JfError::Forbidden);
    }
    let players = &j.inner.syncplay;
    let Some(p) = players.single(token.id) else {
        if op == "join" {
            for tab in players.sockets().get(&token.id).into_iter().flatten() {
                tab.notice(&j, "JoinGroupDenied");
            }
        }
        return Err(JfError::Conflict);
    };
    let _gate = p.gate.lock().await;
    if op == "join" {
        let id = body.str("GroupId").and_then(parse).ok_or(JfError::Validation(&["GroupId"]))?;
        if let Err(e) = p.join(&j, token, id).await {
            p.notice(&j, if matches!(e, JfError::NotFound) { "GroupDoesNotExist" } else { "JoinGroupDenied" });
            return Err(e);
        }
        return Ok(StatusCode::NO_CONTENT);
    }
    if p.binding().is_none() {
        p.notice(&j, "NotInGroup");
        return if op == "leave" { Ok(StatusCode::NO_CONTENT) } else { Err(JfError::NotFound) };
    }
    if op == "leave" {
        if p.binding().as_ref().is_some_and(|b| differs(&body, "GroupId", b.member.offer)) {
            return Err(JfError::Conflict);
        }
        p.leave(&j, None, true);
        return Ok(StatusCode::NO_CONTENT);
    }
    let (member, plan) = p.current(&j).await?;
    let needs_entry = matches!(op, "ready" | "buffering" | "previousitem" | "nextitem");
    if (needs_entry && body.get("PlaylistItemId").is_none())
        || differs(&body, "PlaylistItemId", plan.entry)
        || differs(&body, "GroupId", member.offer)
    {
        return Err(JfError::Conflict);
    }
    if !matches!(op, "ping" | "setignorewait") && !p.sent(member, &plan) {
        return Err(JfError::Conflict);
    }
    let report = match op {
        "ping" => Feedback::Ping(body.number("Ping").ok_or(JfError::Validation(&["Ping"]))?),
        "setignorewait" => {
            let suspend =
                body.get("IgnoreWait").and_then(Value::as_bool).ok_or(JfError::Validation(&["IgnoreWait"]))?;
            if plan.suspended
                && !suspend
                && let Some(b) = p.binding().as_mut()
            {
                b.resume = true;
            }
            Feedback::Suspend(suspend)
        }
        "ready" | "buffering" => {
            let when = body.str("When").and_then(|s| s.parse::<jiff::Timestamp>().ok());
            let clock = &j.inner.context;
            let at = when.map(|t| context::ms(clock.clock().elapsed()) + (t.as_millisecond() - clock.now_ms()));
            let instructed =
                p.binding().as_ref().and_then(|b| b.sent.as_ref()).map(|s| s.instructed).ok_or(JfError::Conflict)?;
            let at = at.filter(|at| *at >= instructed);
            let position = position(&body)?;
            let playing = body.get("IsPlaying").and_then(Value::as_bool).ok_or(JfError::Validation(&["IsPlaying"]))?;
            if op == "ready" {
                Feedback::Ready { at, position, playing }
            } else {
                Feedback::Buffering { at: at.ok_or(JfError::Conflict)? }
            }
        }
        _ => {
            let command = match op {
                "pause" => Command::Pause,
                "unpause" => Command::Resume,
                "seek" => Command::Seek { position_ms: position(&body)? },
                "nextitem" => Command::Next,
                "previousitem" => Command::Previous,
                "stop" => Command::Stop,
                _ => return Err(JfError::NotFound),
            };
            p.joining.control(&p.connection, member, plan.entry, command).await.map_err(error)?;
            return Ok(StatusCode::NO_CONTENT);
        }
    };
    p.feedback(member, &plan, report).await?;
    Ok(StatusCode::NO_CONTENT)
}
