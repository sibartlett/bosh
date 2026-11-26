//! Remote control ([api.md](../../../specs/api.md#remote-control)): the
//! WebSocket where the account's players announce themselves and report
//! their state, and where remotes list them and send commands.
//!
//! A socket is a remote from the start: it's sent the targets its profile
//! sees ([`targets::Targets::list`]) and every change to them, and may send
//! commands. Once it says `hello` it's a player too: it's registered as a
//! target of its account until the socket closes, reports its state with
//! `state`, and is sent the commands meant for it, each answered with
//! `answer` so the remote learns whether it was carried out. Which commands
//! reach which target is [`targets`]' rule: the same account's players
//! only, and of those only the same profile's until switching profile
//! lands.
//!
//! The socket closes when its sign-in ends (checked every
//! [`SESSION_CHECKED_EVERY`] and before each `hello` and command) or its
//! profile changes, with [`CLOSE_SIGNED_OUT`]; when the client stops
//! answering pings, with [`CLOSE_NO_ANSWER`]; and when the server stops.
//! The messages are listed in the OpenAPI document under `x-websockets`.
//!
//! Watching together's messages join here (playback.md#watching-together),
//! and Jellyfin apps' sessions join as targets of their own with phase 1c.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use i18n::Text;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use targets::{
    Capability, Command, Description, Reach, Registration, Sent, Target, TargetError, TargetKind, TargetState, Who,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::language::Lang;
use crate::{AppState, Viewer};

/// How often a socket checks its sign-in still holds, and pings its client.
pub const SESSION_CHECKED_EVERY: Duration = Duration::from_secs(30);
/// The close code for a sign-in that ended, or a profile that changed: the
/// client signs in, or connects again as the new profile.
pub const CLOSE_SIGNED_OUT: u16 = 4401;
/// The close code for a client that stopped answering: it connects again
/// when it's back.
pub const CLOSE_NO_ANSWER: u16 = 4408;
/// The close code when the server stops.
const CLOSE_GOING_AWAY: u16 = 1001;
/// The close code for a client that keeps sending past its pace.
const CLOSE_POLICY: u16 = 1008;
/// How many checks may pass with nothing from the client, pongs included,
/// before it's taken as gone.
const SILENT_CHECKS: u32 = 3;
/// The biggest message a client may send.
const MESSAGE_AT_MOST: usize = 64 * 1024;
/// The most players an account may have announced at once.
pub const PLAYERS_AT_MOST: usize = 32;
/// Commands a player is sent that it hasn't taken yet: more are refused.
const COMMANDS_QUEUED: usize = 16;
/// Commands a remote has sent that haven't answered yet: more are refused.
const COMMANDS_IN_FLIGHT: usize = 8;
/// How long a player has to answer a command.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// Messages a client may send in a burst, and a second after.
const BURST: f64 = 40.0;
const PER_SECOND: f64 = 20.0;
/// Messages refused for the pace before the socket is closed. Each refusal
/// counts one, and `REFUSALS_FORGIVEN` a second are taken off with time, so
/// a client that keeps on at more than a quarter past its pace gets there
/// (at twice its pace, in about seven seconds), and one that went over once
/// starts afresh after a quiet while.
const REFUSED_AT_MOST: f64 = 100.0;
const REFUSALS_FORGIVEN: f64 = 5.0;

/// The socket's messages and close codes, for the OpenAPI document's
/// `x-websockets`, by the socket's path.
pub(crate) fn described() -> Value {
    serde_json::json!({
        "/api/v1/remote": {
            "client": { "$ref": "#/components/schemas/RemoteIn" },
            "server": { "$ref": "#/components/schemas/RemoteOut" },
            "close_codes": {
                "1001": "The server is stopping",
                "1008": "Too many messages",
                "4401": "The sign-in ended, or the profile changed",
                "4408": "The client stopped answering pings",
            },
        }
    })
}

/// A message from a client.
#[derive(Deserialize, ToSchema, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum RemoteIn {
    /// Announces this client as a player of the account: it's listed to
    /// the account's remotes until the socket closes. Once per socket.
    Hello {
        /// The player's own id for its device, as it sends with `/play`.
        device: Uuid,
        /// What it's called, from the browser and system: "Chrome on Mac".
        name: String,
        /// What it can be told to do.
        can: Vec<Capability>,
    },
    /// The player's state, after `hello`: whenever it changes, and every
    /// few seconds while it plays.
    State { state: TargetState },
    /// A command for a target, answered by `done` or `error` with the same
    /// `id`.
    Command {
        /// The client's own number for the command, sent back with its
        /// answer.
        #[serde(default)]
        id: Option<u64>,
        target: Uuid,
        command: Command,
    },
    /// The player's answer to a `command` it was sent, by that command's
    /// `id`, within 5 seconds: carried out, or why not.
    Answer {
        id: u64,
        ok: bool,
        /// Why not, for people.
        #[serde(default)]
        message: Option<String>,
    },
}

/// A target as a remote sees it.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub(crate) struct TargetInfo {
    id: Uuid,
    name: String,
    kind: TargetKind,
    /// What it can be told to do.
    can: Vec<Capability>,
    /// For a player, its own id for its device: a client knows its other
    /// tabs by it, and a remote knows the player again after it reconnects.
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<Uuid>,
    /// Whether this profile's commands reach it. A player on another
    /// profile of the account is listed, without what it plays, but can't
    /// be controlled until switching profile lands (phase 1b).
    reachable: bool,
    state: TargetState,
    /// Why the last thing it was asked to play didn't play, for people: a
    /// cast device that failed after it took the command.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
}

impl TargetInfo {
    /// `listed`, its words in `language`.
    fn new(language: Lang, mut listed: targets::Listed) -> Self {
        let problem = listed.state.problem.take().map(|why| why.render(language.0));
        Self {
            id: listed.id,
            name: listed.description.name,
            kind: listed.description.kind,
            can: listed.description.can,
            device: listed.description.device,
            reachable: listed.reachable,
            state: listed.state,
            problem,
        }
    }
}

/// A message to a client.
#[derive(Serialize, ToSchema, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum RemoteOut {
    /// Every target the profile sees, by name: first, and again whenever
    /// the client may have missed a change.
    Targets { targets: Vec<TargetInfo> },
    /// A target that came, or whose state changed.
    Target { target: Box<TargetInfo> },
    /// A target that went.
    TargetGone { id: Uuid },
    /// This client is listed as the player `id`: its `hello` was taken.
    Announced { id: Uuid },
    /// A command for this client, as a player: it sends `answer` with this
    /// `id`.
    Command { id: u64, command: Command },
    /// The command `id` was carried out.
    Done {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
    },
    /// A message that was refused, in the API's error shape, with the
    /// command's `id` where it was one.
    Error {
        #[serde(skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        code: ErrorCode,
        message: String,
    },
}

impl RemoteOut {
    /// A refusal, its words in the socket's `language` (chosen as it
    /// opened, as a request's is).
    fn error(language: Lang, id: Option<u64>, code: ErrorCode, message: impl Into<Text>) -> Self {
        Self::Error { id, code, message: message.into().render(language.0) }
    }

    fn refused(language: Lang, id: Option<u64>, err: &TargetError) -> Self {
        let (code, message) = match err {
            TargetError::NotFound => (ErrorCode::NotFound, Text::new("remote.notThere")),
            TargetError::OtherProfile => (ErrorCode::OtherProfile, Text::new("remote.otherProfile")),
            TargetError::NotSupported(_) => (ErrorCode::NotSupported, Text::new("remote.notSupported")),
            TargetError::Gone => (ErrorCode::Gone, Text::new("remote.wentAway")),
            TargetError::Busy => (ErrorCode::Unavailable, Text::new("remote.busy")),
            TargetError::NoAnswer => (ErrorCode::Unavailable, Text::new("remote.noAnswer")),
            TargetError::Refused => (ErrorCode::Unavailable, Text::new("remote.refused")),
            TargetError::PairingNeeded => (ErrorCode::PairingNeeded, Text::new("remote.pairingNeeded")),
            TargetError::Unreachable => (ErrorCode::CastUnreachable, Text::new("remote.castUnreachable")),
            TargetError::NotPlayable => (ErrorCode::NotCastable, Text::new("remote.notCastable")),
            TargetError::Said(why) => (ErrorCode::Unavailable, why.clone()),
            // What the player said, as it said it.
            TargetError::Failed(why) => return Self::Error { id, code: ErrorCode::Unavailable, message: why.clone() },
        };
        Self::error(language, id, code, message)
    }
}

type Waiting = HashMap<u64, oneshot::Sender<Result<(), TargetError>>>;

/// The server's own player on the other end of a socket, as a target.
struct SocketPlayer {
    owner: Who,
    description: Description,
    state: Mutex<TargetState>,
    /// Commands for the socket to pass on, by their number.
    commands: mpsc::Sender<(u64, Command)>,
    /// The commands passed on and not answered yet, by their number.
    waiting: Mutex<Waiting>,
    next: AtomicU64,
}

impl SocketPlayer {
    fn waiting(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The player answered command `id`.
    fn answered(&self, id: u64, answer: Result<(), TargetError>) {
        if let Some(waiting) = self.waiting().remove(&id) {
            let _ = waiting.send(answer);
        }
    }
}

impl Target for SocketPlayer {
    fn describe(&self) -> Description {
        self.description.clone()
    }

    fn state(&self) -> TargetState {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn reach(&self, who: &Who) -> Reach {
        targets::player_reach(self.owner, who)
    }

    fn send(&self, command: Command, _from: Who) -> Sent<'_> {
        // The player plays as its own session's profile, which is the
        // sender's (targets::player_reach): its reports keep the progress.
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        self.waiting().insert(id, answer);
        let queued = match self.commands.try_send((id, command)) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(TargetError::Busy),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(TargetError::Gone),
        };
        Box::pin(async move {
            if let Err(err) = queued {
                self.waiting().remove(&id);
                return Err(err);
            }
            match tokio::time::timeout(ANSWER_WITHIN, answered).await {
                Ok(Ok(answer)) => answer,
                // The socket closed with the command unanswered.
                Ok(Err(_)) => Err(TargetError::Gone),
                Err(_) => {
                    self.waiting().remove(&id);
                    Err(TargetError::NoAnswer)
                }
            }
        })
    }
}

/// A command message's own `id`, if `value` is one that has it.
fn command_id(value: &Value) -> Option<u64> {
    (value["type"] == "command").then(|| value.get("id").and_then(Value::as_u64)).flatten()
}

/// `host` without the port its scheme has by default.
fn without_default_port<'a>(scheme: &str, host: &'a str) -> &'a str {
    let default = if scheme.eq_ignore_ascii_case("https") { ":443" } else { ":80" };
    host.strip_suffix(default).unwrap_or(host)
}

/// The host a `Forwarded` header names first, if it names one.
fn forwarded_host(value: &str) -> Option<&str> {
    let first = value.split(',').next()?;
    first.split(';').find_map(|pair| {
        let (name, value) = pair.trim().split_once('=')?;
        name.eq_ignore_ascii_case("host").then(|| value.trim_matches('"'))
    })
}

/// Whether a browser's request comes from the page this server serves: a
/// WebSocket isn't held to the same origin, so another site's page could
/// otherwise open one with the session's cookie. A request without
/// `Origin` isn't a browser's page. Behind a proxy that rewrites `Host`,
/// the address asked for is the first in `X-Forwarded-Host` or
/// `Forwarded`, which a page can't set.
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Some((scheme, origin)) = origin.to_str().ok().and_then(|o| o.split_once("://")) else {
        return false;
    };
    let origin = without_default_port(scheme, origin);
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let asked = [
        text(header::HOST.as_str()),
        text("x-forwarded-host").and_then(|v| v.split(',').next()).map(str::trim),
        text(header::FORWARDED.as_str()).and_then(forwarded_host),
    ];
    asked.into_iter().flatten().any(|host| without_default_port(scheme, host).eq_ignore_ascii_case(origin))
}

/// The remote control socket (upgraded from `GET`): players announce
/// themselves and report their state; remotes list the account's players
/// and send them commands. Messages are JSON, each with a `type`: the
/// client's are `RemoteIn`, the server's `RemoteOut` (`x-websockets`).
///
/// Only the account's own players are listed and reached; of those, a
/// player on another profile is listed but refused (`other_profile`)
/// until switching profile lands. The socket closes with code 4401 when the
/// sign-in ends or the profile changes, 4408 when the client stops
/// answering pings, and 1001 when the server stops.
#[utoipa::path(
    get,
    path = "/remote",
    operation_id = "remote",
    tag = "remote",
    responses(
        (status = 101, description = "Upgraded to the WebSocket"),
        (status = 400, description = "Not a WebSocket request", body = ApiError),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "From another site's page", body = ApiError),
    ),
    extensions(("x-access" = json!("session"))),
)]
pub(crate) async fn socket(
    State(state): State<AppState>,
    language: Lang,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    if !same_origin(&headers) {
        return ApiError::new(ErrorCode::Forbidden, "remote.notFromThisServer").into_response();
    }
    let Ok(upgrade) = upgrade else {
        return ApiError::new(ErrorCode::BadRequest, "remote.notAWebSocket").into_response();
    };
    upgrade
        .max_message_size(MESSAGE_AT_MOST)
        .on_upgrade(move |socket| Remote::new(state, headers, viewer, language).run(socket))
}

/// How fast a client may send: a bucket of [`BURST`] refilled at
/// [`PER_SECOND`].
struct Pace {
    tokens: f64,
    at: Duration,
}

impl Pace {
    fn allows(&mut self, now: Duration) -> bool {
        let since = now.saturating_sub(self.at).as_secs_f64();
        self.at = now;
        self.tokens = (self.tokens + since * PER_SECOND).min(BURST);
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// Refusals for the pace, forgiven with time ([`REFUSED_AT_MOST`]).
#[derive(Default)]
struct Refusals {
    count: f64,
    at: Duration,
    /// Whether the last message was refused: only the first of a run of
    /// refusals is said, but for commands.
    refusing: bool,
}

impl Refusals {
    fn forgive(&mut self, now: Duration) {
        let since = now.saturating_sub(self.at).as_secs_f64();
        self.at = now;
        self.count = (self.count - since * REFUSALS_FORGIVEN).max(0.0);
    }

    fn allowed(&mut self, now: Duration) {
        self.forgive(now);
        self.refusing = false;
    }

    /// Counts a refusal: whether it's the first of a run, or `None` when
    /// it's one too many.
    fn refused(&mut self, now: Duration) -> Option<bool> {
        self.forgive(now);
        self.count += 1.0;
        if self.count >= REFUSED_AT_MOST {
            return None;
        }
        Some(!std::mem::replace(&mut self.refusing, true))
    }
}

/// A message's `type` and `id`, read without keeping the rest.
#[derive(Deserialize)]
struct Peek {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<u64>,
}

/// A command message's own `id`, read cheaply, if `text` is one that has it.
fn peek_command_id(text: &str) -> Option<u64> {
    let peek = serde_json::from_str::<Peek>(text).ok()?;
    if peek.kind.as_deref() == Some("command") { peek.id } else { None }
}

/// One socket's side.
struct Remote {
    state: AppState,
    /// The upgrade's headers, to check its sign-in again.
    headers: HeaderMap,
    viewer: Viewer,
    who: Who,
    /// The language its refusals are in, chosen as it opened.
    language: Lang,
    /// This client as a player, once it said `hello`.
    player: Option<(Registration, Arc<SocketPlayer>)>,
    /// The targets this client was told of, so it's told when one goes.
    shown: HashSet<Uuid>,
    pace: Pace,
    refused: Refusals,
    /// Checks since anything came from the client.
    silent: u32,
}

/// What a socket does next.
enum Next {
    Carry,
    /// Says this, then carries on.
    Say(Box<RemoteOut>),
    Close(u16, &'static str),
}

impl Next {
    fn say(out: RemoteOut) -> Self {
        Self::Say(Box::new(out))
    }
}

impl Remote {
    fn new(state: AppState, headers: HeaderMap, viewer: Viewer, language: Lang) -> Self {
        let now = state.context.clock().elapsed();
        Self {
            state,
            headers,
            who: Who { account: viewer.account, profile: viewer.profile },
            viewer,
            language,
            player: None,
            shown: HashSet::new(),
            pace: Pace { tokens: BURST, at: now },
            refused: Refusals::default(),
            silent: 0,
        }
    }

    async fn run(mut self, mut socket: WebSocket) {
        let mut changes = self.state.targets.changes();
        let mut stopping = self.state.stopping.subscribe();
        let (commands, mut for_me) = mpsc::channel(COMMANDS_QUEUED);
        let mut answers: JoinSet<RemoteOut> = JoinSet::new();
        let mut check = tokio::time::interval(self.state.session_check());
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        check.reset();

        let first = self.everything();
        if !send(&mut socket, &first).await {
            return;
        }
        loop {
            let next = tokio::select! {
                message = socket.recv() => match message {
                    Some(Ok(message)) => {
                        self.silent = 0;
                        match message {
                            Message::Text(text) => self.message(&text, &commands, &mut answers).await,
                            Message::Binary(_) => self.paced(None).unwrap_or_else(|| {
                                Next::say(RemoteOut::error(self.language, None, ErrorCode::BadRequest, "remote.notText"))
                            }),
                            Message::Close(_) => return,
                            // Pings are answered by the socket itself.
                            Message::Ping(_) | Message::Pong(_) => Next::Carry,
                        }
                    }
                    None | Some(Err(_)) => return,
                },
                // A command its sender gave up waiting for isn't carried
                // out late: the sender was told it wasn't.
                Some((id, command)) = for_me.recv() => match &self.player {
                    Some((_, player)) if player.waiting().contains_key(&id) => Next::say(RemoteOut::Command { id, command }),
                    _ => Next::Carry,
                },
                Some(answer) = answers.join_next() => match answer {
                    Ok(answer) => Next::say(answer),
                    Err(_) => Next::Carry,
                },
                change = changes.recv() => {
                    let out = match change {
                        Ok(targets::Change::Changed(id)) => self.changed(id),
                        Ok(targets::Change::Gone(id)) => self.shown.remove(&id).then_some(RemoteOut::TargetGone { id }),
                        // Fell behind: everything again.
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => Some(self.everything()),
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    };
                    out.map_or(Next::Carry, Next::say)
                }
                _ = check.tick() => self.checked(&mut socket).await,
                () = async { let _ = stopping.wait_for(|&stop| stop).await; } => Next::Close(CLOSE_GOING_AWAY, "The server is stopping."),
            };
            match next {
                Next::Carry => {}
                Next::Say(out) => {
                    let out = *out;
                    if !send(&mut socket, &out).await {
                        return;
                    }
                }
                Next::Close(code, reason) => {
                    let frame = CloseFrame { code, reason: Utf8Bytes::from_static(reason) };
                    let _ = socket.send(Message::Close(Some(frame))).await;
                    // Dropping the registration takes the player off the list.
                    return;
                }
            }
        }
    }

    /// Every target this client sees, noted as shown.
    fn everything(&mut self) -> RemoteOut {
        let listed = self.state.targets.list(&self.who);
        self.shown = listed.iter().map(|l| l.id).collect();
        RemoteOut::Targets { targets: listed.into_iter().map(|l| TargetInfo::new(self.language, l)).collect() }
    }

    /// What this client is told of a change to `id`: the target as it is
    /// now, or that it went from what this client sees.
    fn changed(&mut self, id: Uuid) -> Option<RemoteOut> {
        match self.state.targets.find(&self.who, id) {
            Some(listed) => {
                self.shown.insert(id);
                Some(RemoteOut::Target { target: Box::new(TargetInfo::new(self.language, listed)) })
            }
            None => self.shown.remove(&id).then_some(RemoteOut::TargetGone { id }),
        }
    }

    /// The check every [`SESSION_CHECKED_EVERY`]: the sign-in still holds,
    /// and the client still answers.
    async fn checked(&mut self, socket: &mut WebSocket) -> Next {
        if let close @ Next::Close(..) = self.still_signed_in(false).await {
            return close;
        }
        self.silent += 1;
        if self.silent >= SILENT_CHECKS || socket.send(Message::Ping(Default::default())).await.is_err() {
            return Next::Close(CLOSE_NO_ANSWER, "No answer.");
        }
        Next::Carry
    }

    /// Whether the sign-in still holds, as the same account and profile. A
    /// sign-in that can't be checked now is taken as holding until the next
    /// check. `used`: for what the client asked (`hello`, `command`), which
    /// counts as using the session, as a request does; the timed check
    /// doesn't, so an idle tab doesn't keep a session alive.
    async fn still_signed_in(&self, used: bool) -> Next {
        match self.state.auth.check(&self.headers, used).await {
            Err(()) => Next::Carry,
            Ok(Some(now)) if now.account == self.viewer.account && now.profile == self.viewer.profile => Next::Carry,
            Ok(_) => Next::Close(CLOSE_SIGNED_OUT, "Signed out, or the profile changed."),
        }
    }

    /// `None` when a message may come now; else what's said, or the close
    /// for a client that keeps on. Checked before the message is read: a
    /// refused one is only peeked at for a command's `id`. A command's
    /// refusal is said, by its id, for the remote waiting on it; other
    /// refusals only the first of a run, so refusals don't make as many
    /// messages as they refuse.
    fn paced(&mut self, text: Option<&str>) -> Option<Next> {
        let now = self.state.context.clock().elapsed();
        if self.pace.allows(now) {
            self.refused.allowed(now);
            return None;
        }
        let Some(first) = self.refused.refused(now) else {
            return Some(Next::Close(CLOSE_POLICY, "Too many messages."));
        };
        let id = text.and_then(peek_command_id);
        Some(if first || id.is_some() {
            Next::say(RemoteOut::error(self.language, id, ErrorCode::TooManyRequests, "remote.tooManyMessages"))
        } else {
            Next::Carry
        })
    }

    async fn message(
        &mut self,
        text: &str,
        commands: &mpsc::Sender<(u64, Command)>,
        answers: &mut JoinSet<RemoteOut>,
    ) -> Next {
        if let Some(refused) = self.paced(Some(text)) {
            return refused;
        }
        // A command's own number, read leniently, so a refusal names it.
        let value = serde_json::from_str::<Value>(text).ok();
        let id = value.as_ref().and_then(command_id);
        let message = match value.map(serde_json::from_value::<RemoteIn>) {
            Some(Ok(message)) => message,
            Some(Err(err)) => {
                // What the reader said is as it said it: names of fields.
                return Next::say(RemoteOut::error(
                    self.language,
                    id,
                    ErrorCode::BadRequest,
                    Text::new("remote.unreadable").with("why", err),
                ));
            }
            None => return Next::say(RemoteOut::error(self.language, None, ErrorCode::BadRequest, "remote.notJson")),
        };
        match message {
            RemoteIn::Hello { device, name, can } => match self.still_signed_in(true).await {
                Next::Carry => self.hello(device, name, can, commands),
                close => close,
            },
            RemoteIn::State { state } => self.report(state),
            RemoteIn::Answer { id, ok, message } => {
                if let Some((_, player)) = &self.player {
                    let answer = if ok {
                        Ok(())
                    } else {
                        let why = message.map(|m| targets::cut(m.trim().to_owned())).filter(|m| !m.is_empty());
                        Err(why.map_or(TargetError::Refused, TargetError::Failed))
                    };
                    player.answered(id, answer);
                }
                Next::Carry
            }
            RemoteIn::Command { id, target, command } => {
                if let close @ Next::Close(..) = self.still_signed_in(true).await {
                    return close;
                }
                if answers.len() >= COMMANDS_IN_FLIGHT {
                    return Next::say(RemoteOut::error(
                        self.language,
                        id,
                        ErrorCode::TooManyRequests,
                        "remote.tooManyCommands",
                    ));
                }
                // A player answers, a device may take its time: the socket
                // carries on meanwhile.
                let (targets, who, language) = (self.state.targets.clone(), self.who, self.language);
                answers.spawn(async move {
                    match targets.send(&who, target, command).await {
                        Ok(()) => RemoteOut::Done { id },
                        Err(err) => RemoteOut::refused(language, id, &err),
                    }
                });
                Next::Carry
            }
        }
    }

    fn hello(
        &mut self,
        device: Uuid,
        name: String,
        can: Vec<Capability>,
        commands: &mpsc::Sender<(u64, Command)>,
    ) -> Next {
        if self.player.is_some() {
            return Next::say(RemoteOut::error(self.language, None, ErrorCode::Conflict, "remote.alreadyAnnounced"));
        }
        let players =
            self.state.targets.list(&self.who).iter().filter(|l| l.description.kind == TargetKind::Player).count();
        if players >= PLAYERS_AT_MOST {
            return Next::say(RemoteOut::error(
                self.language,
                None,
                ErrorCode::Conflict,
                Text::new("remote.tooManyPlayers").with("most", PLAYERS_AT_MOST),
            ));
        }
        let mut can = can;
        can.sort_by_key(|c| *c as u8);
        can.dedup();
        let name = targets::cut(name.trim().to_owned());
        let name = if name.is_empty() { self.language.t("remote.aBrowser") } else { name };
        let player = Arc::new(SocketPlayer {
            owner: self.who,
            description: Description {
                name,
                kind: TargetKind::Player,
                can,
                profile: Some(self.who.profile),
                device: Some(device),
            },
            state: Mutex::new(TargetState::default()),
            commands: commands.clone(),
            waiting: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        });
        let id = self.state.context.new_id();
        let registration = self.state.targets.add(id, player.clone());
        self.player = Some((registration, player));
        Next::say(RemoteOut::Announced { id })
    }

    fn report(&mut self, state: TargetState) -> Next {
        let Some((registration, player)) = &self.player else {
            return Next::say(RemoteOut::error(self.language, None, ErrorCode::BadRequest, "remote.helloFirst"));
        };
        let state = state.bounded();
        let mut held = player.state.lock().unwrap_or_else(PoisonError::into_inner);
        if *held != state {
            *held = state;
            drop(held);
            registration.changed();
        }
        Next::Carry
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        // Commands still waiting on this player's answer never get one.
        if let Some((_, player)) = &self.player {
            player.waiting().clear();
        }
    }
}

/// Sends `message`; false when the socket is gone.
async fn send(socket: &mut WebSocket, message: &RemoteOut) -> bool {
    match serde_json::to_string(message) {
        Ok(text) => socket.send(Message::Text(text.into())).await.is_ok(),
        Err(err) => {
            tracing::error!("a remote message can't be written: {err}");
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::HeaderValue;

    use super::*;

    #[test]
    fn a_targets_problem_is_written_beside_its_state_in_the_sockets_language() {
        let listed = targets::Listed {
            id: Uuid::nil(),
            description: Description {
                name: "Living room TV".into(),
                kind: TargetKind::GoogleCast,
                can: vec![Capability::Play],
                profile: None,
                device: None,
            },
            state: TargetState { problem: Some(Text::new("remote.notCastable")), ..TargetState::default() },
            reachable: true,
        };
        let info = serde_json::to_value(TargetInfo::new(Lang("en"), listed)).unwrap();
        assert_eq!(info["problem"], "That device doesn't play this.");
        assert!(info["state"].get("problem").is_none(), "{info}");
    }

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(*name, HeaderValue::from_static(value));
        }
        headers
    }

    #[test]
    fn only_this_servers_pages_open_it() {
        assert!(same_origin(&headers(&[("host", "bosh.local:8096"), ("origin", "http://bosh.local:8096")])));
        assert!(same_origin(&headers(&[("host", "Bosh.Local"), ("origin", "https://bosh.local")])));
        assert!(same_origin(&headers(&[("host", "bosh.local:8096")])), "not a browser's page");
        assert!(!same_origin(&headers(&[("host", "bosh.local:8096"), ("origin", "http://evil.example")])));
        assert!(!same_origin(&headers(&[("host", "bosh.local:8096"), ("origin", "http://bosh.local:9000")])));
        assert!(!same_origin(&headers(&[("host", "bosh.local"), ("origin", "null")])));
    }

    #[test]
    fn behind_a_proxy_the_address_asked_for_counts() {
        // nginx's default rewrites Host; the address asked for comes beside.
        let proxied = |name, value| {
            headers(&[("host", "127.0.0.1:2674"), (name, value), ("origin", "https://media.example.org")])
        };
        assert!(same_origin(&proxied("x-forwarded-host", "media.example.org")));
        assert!(same_origin(&proxied("x-forwarded-host", "media.example.org:443")), "the default port");
        assert!(same_origin(&proxied("x-forwarded-host", "media.example.org, 10.0.0.2")), "the first of a chain");
        assert!(same_origin(&proxied("forwarded", "for=192.0.2.60;proto=https;host=media.example.org")));
        assert!(same_origin(&proxied("forwarded", "host=\"media.example.org\", host=inner")));
        assert!(!same_origin(&proxied("x-forwarded-host", "10.0.0.2, media.example.org")), "only the first");
        assert!(!same_origin(&headers(&[("host", "127.0.0.1:2674"), ("origin", "https://media.example.org")])));
    }

    #[test]
    fn a_burst_then_the_pace() {
        let mut pace = Pace { tokens: BURST, at: Duration::ZERO };
        let allowed = (0..100).filter(|_| pace.allows(Duration::ZERO)).count();
        assert_eq!(allowed as f64, BURST);
        assert!(pace.allows(Duration::from_millis(100)), "refilled as time goes");
    }
    #[test]
    fn refusals_are_forgiven_with_time() {
        let mut refusals = Refusals::default();
        let at = Duration::from_secs;
        // The first of a run is said; then not, until one is let through.
        assert_eq!(refusals.refused(at(0)), Some(true));
        assert_eq!(refusals.refused(at(0)), Some(false));
        refusals.allowed(at(0));
        assert_eq!(refusals.refused(at(0)), Some(true));
        // 99 at once: the next is one too many...
        for _ in 3..98 {
            refusals.refused(at(0));
        }
        assert_eq!(refusals.refused(at(0)), Some(false));
        assert_eq!(refusals.refused(at(0)), None);
        // ...but after a quiet while it starts afresh.
        let mut later = Refusals::default();
        for _ in 0..95 {
            later.refused(at(0));
        }
        later.allowed(at(60));
        assert!(later.refused(at(60)).is_some() && later.count < 2.0);
    }

    #[test]
    fn a_refused_command_is_peeked_at_for_its_id() {
        assert_eq!(peek_command_id(r#"{"type":"command","id":7,"target":"x","command":{"type":"pause"}}"#), Some(7));
        assert_eq!(peek_command_id(r#"{"type":"state","id":7}"#), None);
        assert_eq!(peek_command_id("not json"), None);
    }
}
