//! Remote control ([api.md](../../../specs/api.md#remote-control)): the
//! WebSocket where the account's players announce themselves and report
//! their state, and where remotes list them and send commands.
//!
//! A socket is a remote from the start: it's sent the targets its profile
//! sees ([`targets::Targets::list`]) and every change to them, and may send
//! commands. Once it says `hello` it's a player too: it's registered as a
//! target of its account until the socket closes, reports its state with
//! `state`, and is sent the commands meant for it. Which commands reach
//! which target is [`targets`]' rule: the same account's players only,
//! and of those only the same profile's until switching profile lands.
//!
//! The socket closes when its sign-in ends (checked every
//! [`SESSION_CHECKED_EVERY`] and before each command) or its profile
//! changes, with [`CLOSE_SIGNED_OUT`], and when the server stops. The
//! messages are listed in the OpenAPI document under `x-websockets`.
//!
//! Watching together's messages join here (playback.md#watching-together),
//! and Jellyfin apps' sessions join as targets of their own with phase 1c.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use targets::{
    Capability, Command, Description, Reach, Registration, Sent, Target, TargetError, TargetKind, TargetState, Who,
};
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{ApiError, ErrorCode};
use crate::{AppState, Viewer};

/// How often a socket checks its sign-in still holds.
pub const SESSION_CHECKED_EVERY: Duration = Duration::from_secs(30);
/// The close code for a sign-in that ended, or a profile that changed: the
/// client signs in, or connects again as the new profile.
pub const CLOSE_SIGNED_OUT: u16 = 4401;
/// The socket's messages and close codes, for the OpenAPI document's
/// `x-websockets`, by the socket's path.
pub(crate) fn described() -> serde_json::Value {
    serde_json::json!({
        "/api/v1/remote": {
            "client": { "$ref": "#/components/schemas/RemoteIn" },
            "server": { "$ref": "#/components/schemas/RemoteOut" },
            "close_codes": { "1001": "The server is stopping", "4401": "The sign-in ended, or the profile changed" },
        }
    })
}

/// The close code when the server stops.
const CLOSE_GOING_AWAY: u16 = 1001;
/// The biggest message a client may send.
const MESSAGE_AT_MOST: usize = 64 * 1024;
/// The most players an account may have announced at once.
pub const PLAYERS_AT_MOST: usize = 32;
/// Commands a player is sent that it hasn't taken yet: more are refused.
const COMMANDS_QUEUED: usize = 16;
/// Commands a remote has sent that haven't answered yet: more are refused.
const COMMANDS_IN_FLIGHT: usize = 8;
/// Messages a client may send in a burst, and a second after.
const BURST: f64 = 40.0;
const PER_SECOND: f64 = 20.0;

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
    /// tabs by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<Uuid>,
    /// Whether this profile's commands reach it. A player on another
    /// profile of the account is listed but can't be controlled until
    /// switching profile lands (phase 1b).
    reachable: bool,
    state: TargetState,
}

impl From<targets::Listed> for TargetInfo {
    fn from(listed: targets::Listed) -> Self {
        Self {
            id: listed.id,
            name: listed.description.name,
            kind: listed.description.kind,
            can: listed.description.can,
            device: listed.description.device,
            reachable: listed.reachable,
            state: listed.state,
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
    Target { target: TargetInfo },
    /// A target that went.
    TargetGone { id: Uuid },
    /// This client is listed as the player `id`: its `hello` was taken.
    Announced { id: Uuid },
    /// A command for this client, as a player.
    Command { command: Command },
    /// The command `id` reached its target.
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
    fn error(id: Option<u64>, code: ErrorCode, message: impl Into<String>) -> Self {
        Self::Error { id, code, message: message.into() }
    }

    fn refused(id: Option<u64>, err: &TargetError) -> Self {
        match err {
            TargetError::NotFound => Self::error(id, ErrorCode::NotFound, "That player isn't there any more."),
            TargetError::OtherProfile => Self::error(
                id,
                ErrorCode::OtherProfile,
                "That player is on another profile. Switch it to this profile to control it from here.",
            ),
            TargetError::NotSupported(_) => Self::error(id, ErrorCode::NotSupported, "That player can't do that."),
            TargetError::Gone => Self::error(id, ErrorCode::Gone, "That player went away."),
            TargetError::Failed(why) => Self::error(id, ErrorCode::Unavailable, why.clone()),
        }
    }
}

/// The server's own player on the other end of a socket, as a target.
struct SocketPlayer {
    owner: Who,
    description: Description,
    state: Mutex<TargetState>,
    commands: mpsc::Sender<Command>,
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
        let sent = match self.commands.try_send(command) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                Err(TargetError::Failed("That player is busy. Try again in a moment.".into()))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err(TargetError::Gone),
        };
        Box::pin(std::future::ready(sent))
    }
}

/// Whether a browser's request comes from the page this server serves: a
/// WebSocket isn't held to the same origin, so another site's page could
/// otherwise open one with the session's cookie. A request without
/// `Origin` isn't a browser's page.
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Some(origin) = origin.to_str().ok().and_then(|o| o.split_once("://")).map(|(_, rest)| rest) else {
        return false;
    };
    let hosts = [header::HOST.as_str(), "x-forwarded-host"];
    hosts.iter().filter_map(|name| headers.get(*name)?.to_str().ok()).any(|host| host.eq_ignore_ascii_case(origin))
}

/// The remote control socket (upgraded from `GET`): players announce
/// themselves and report their state; remotes list the account's players
/// and send them commands. Messages are JSON, each with a `type`: the
/// client's are `RemoteIn`, the server's `RemoteOut` (`x-websockets`).
///
/// Only the account's own players are listed and reached; of those, a
/// player on another profile is listed but refused (`other_profile`)
/// until switching profile lands. The socket closes with code 4401 when the
/// sign-in ends or the profile changes, and 1001 when the server stops.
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
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    if !same_origin(&headers) {
        return ApiError::new(ErrorCode::Forbidden, "Remote control opens only from this server's own pages.")
            .into_response();
    }
    let Ok(upgrade) = upgrade else {
        return ApiError::new(ErrorCode::BadRequest, "This address takes a WebSocket.").into_response();
    };
    upgrade.max_message_size(MESSAGE_AT_MOST).on_upgrade(move |socket| Remote::new(state, headers, viewer).run(socket))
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

/// One socket's side.
struct Remote {
    state: AppState,
    /// The upgrade's headers, to check its sign-in again.
    headers: HeaderMap,
    viewer: Viewer,
    who: Who,
    /// This client as a player, once it said `hello`.
    player: Option<(Registration, Arc<SocketPlayer>)>,
    /// The targets this client was told of, so it's told when one goes.
    shown: HashSet<Uuid>,
    pace: Pace,
}

/// What a socket does next.
enum Next {
    Carry,
    Close(u16, &'static str),
}

impl Remote {
    fn new(state: AppState, headers: HeaderMap, viewer: Viewer) -> Self {
        let now = state.context.clock().elapsed();
        Self {
            state,
            headers,
            who: Who { account: viewer.account, profile: viewer.profile },
            viewer,
            player: None,
            shown: HashSet::new(),
            pace: Pace { tokens: BURST, at: now },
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
        let mut next = if send(&mut socket, &first).await { Next::Carry } else { return };
        while let Next::Carry = next {
            next = tokio::select! {
                message = socket.recv() => match message {
                    Some(Ok(Message::Text(text))) => self.message(&text, &commands, &mut answers, &mut socket).await,
                    Some(Ok(Message::Binary(_))) => {
                        let refused = RemoteOut::error(None, ErrorCode::BadRequest, "Messages are JSON text.");
                        if send(&mut socket, &refused).await { Next::Carry } else { return }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                    Some(Ok(_)) => Next::Carry,
                },
                Some(command) = for_me.recv() => {
                    if send(&mut socket, &RemoteOut::Command { command }).await { Next::Carry } else { return }
                }
                Some(answer) = answers.join_next() => match answer {
                    Ok(answer) => if send(&mut socket, &answer).await { Next::Carry } else { return },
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
                    match out {
                        Some(out) if !send(&mut socket, &out).await => return,
                        _ => Next::Carry,
                    }
                }
                _ = check.tick() => self.still_signed_in().await,
                () = async { let _ = stopping.wait_for(|&stop| stop).await; } => Next::Close(CLOSE_GOING_AWAY, "The server is stopping."),
            };
        }
        if let Next::Close(code, reason) = next {
            let frame = CloseFrame { code, reason: Utf8Bytes::from_static(reason) };
            let _ = socket.send(Message::Close(Some(frame))).await;
        }
        // Dropping the registration takes the player off the list.
    }

    /// Every target this client sees, noted as shown.
    fn everything(&mut self) -> RemoteOut {
        let listed = self.state.targets.list(&self.who);
        self.shown = listed.iter().map(|l| l.id).collect();
        RemoteOut::Targets { targets: listed.into_iter().map(TargetInfo::from).collect() }
    }

    /// What this client is told of a change to `id`: the target as it is
    /// now, or that it went from what this client sees.
    fn changed(&mut self, id: Uuid) -> Option<RemoteOut> {
        match self.state.targets.find(&self.who, id) {
            Some(listed) => {
                self.shown.insert(id);
                Some(RemoteOut::Target { target: listed.into() })
            }
            None => self.shown.remove(&id).then_some(RemoteOut::TargetGone { id }),
        }
    }

    /// Whether the sign-in still holds, as the same account and profile.
    async fn still_signed_in(&self) -> Next {
        match self.state.auth.viewer(&self.headers).await {
            Some(now) if now.account == self.viewer.account && now.profile == self.viewer.profile => Next::Carry,
            _ => Next::Close(CLOSE_SIGNED_OUT, "Signed out, or the profile changed."),
        }
    }

    async fn message(
        &mut self,
        text: &str,
        commands: &mpsc::Sender<Command>,
        answers: &mut JoinSet<RemoteOut>,
        socket: &mut WebSocket,
    ) -> Next {
        if !self.pace.allows(self.state.context.clock().elapsed()) {
            let refused = RemoteOut::error(None, ErrorCode::TooManyRequests, "Too many messages. Slow down.");
            return if send(socket, &refused).await { Next::Carry } else { Next::Close(1000, "") };
        }
        let message = match serde_json::from_str::<RemoteIn>(text) {
            Ok(message) => message,
            Err(err) => {
                let refused =
                    RemoteOut::error(None, ErrorCode::BadRequest, format!("That message can't be read: {err}"));
                return if send(socket, &refused).await { Next::Carry } else { Next::Close(1000, "") };
            }
        };
        let answer = match message {
            RemoteIn::Hello { device, name, can } => {
                if let Next::Close(code, reason) = self.still_signed_in().await {
                    return Next::Close(code, reason);
                }
                self.hello(device, name, can, commands)
            }
            RemoteIn::State { state } => self.report(state),
            RemoteIn::Command { id, target, command } => {
                if let Next::Close(code, reason) = self.still_signed_in().await {
                    return Next::Close(code, reason);
                }
                if answers.len() >= COMMANDS_IN_FLIGHT {
                    Some(RemoteOut::error(id, ErrorCode::TooManyRequests, "Too many commands at once. Wait for them."))
                } else {
                    // A device may take its time: the socket carries on meanwhile.
                    let (targets, who) = (self.state.targets.clone(), self.who);
                    answers.spawn(async move {
                        match targets.send(&who, target, command).await {
                            Ok(()) => RemoteOut::Done { id },
                            Err(err) => RemoteOut::refused(id, &err),
                        }
                    });
                    None
                }
            }
        };
        match answer {
            Some(answer) if !send(socket, &answer).await => Next::Close(1000, ""),
            _ => Next::Carry,
        }
    }

    fn hello(
        &mut self,
        device: Uuid,
        name: String,
        can: Vec<Capability>,
        commands: &mpsc::Sender<Command>,
    ) -> Option<RemoteOut> {
        if self.player.is_some() {
            return Some(RemoteOut::error(None, ErrorCode::Conflict, "This connection already announced its player."));
        }
        let players =
            self.state.targets.list(&self.who).iter().filter(|l| l.description.kind == TargetKind::Player).count();
        if players >= PLAYERS_AT_MOST {
            return Some(RemoteOut::error(
                None,
                ErrorCode::Conflict,
                format!("The account has {PLAYERS_AT_MOST} players open already. Close one first."),
            ));
        }
        let mut can = can;
        can.sort_by_key(|c| *c as u8);
        can.dedup();
        let name = targets::cut(name.trim().to_owned());
        let name = if name.is_empty() { "A browser".to_owned() } else { name };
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
        });
        let id = self.state.context.new_id();
        let registration = self.state.targets.add(id, player.clone());
        self.player = Some((registration, player));
        Some(RemoteOut::Announced { id })
    }

    fn report(&mut self, state: TargetState) -> Option<RemoteOut> {
        let Some((registration, player)) = &self.player else {
            return Some(RemoteOut::error(None, ErrorCode::BadRequest, "Say hello as a player before its state."));
        };
        let state = state.bounded();
        let mut held = player.state.lock().unwrap_or_else(PoisonError::into_inner);
        if *held != state {
            *held = state;
            drop(held);
            registration.changed();
        }
        None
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
        assert!(same_origin(&headers(&[
            ("host", "127.0.0.1:8096"),
            ("x-forwarded-host", "media.example.org"),
            ("origin", "https://media.example.org"),
        ])));
        assert!(!same_origin(&headers(&[("host", "bosh.local:8096"), ("origin", "http://evil.example")])));
        assert!(!same_origin(&headers(&[("host", "bosh.local:8096"), ("origin", "http://bosh.local:9000")])));
        assert!(!same_origin(&headers(&[("host", "bosh.local"), ("origin", "null")])));
    }

    #[test]
    fn a_burst_then_the_pace() {
        let mut pace = Pace { tokens: BURST, at: Duration::ZERO };
        let allowed = (0..100).filter(|_| pace.allows(Duration::ZERO)).count();
        assert_eq!(allowed as f64, BURST);
        assert!(pace.allows(Duration::from_millis(100)), "refilled as time goes");
    }
}
