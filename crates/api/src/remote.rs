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
//! The sign-in is checked every [`SESSION_CHECKED_EVERY`] and before each
//! `hello` and command. When its session switches profile, the socket
//! switches with it in place (`profile`, then the targets again, its player
//! kept as the new profile's); it closes when its sign-in ends, with
//! [`CLOSE_SIGNED_OUT`]; when the client stops answering pings, with
//! [`CLOSE_NO_ANSWER`]; when another socket of the same tab announced its
//! player in this one's place, with [`CLOSE_REPLACED`]; and when the server
//! stops. The messages are listed in the OpenAPI document under
//! `x-websockets`.
//!
//! A browser's tabs are listed as one player, by an id made from the
//! account and its device ([`browser_id`]), so a remote's choice is the
//! browser's, whichever of its tabs is open; its commands go to its tab
//! that plays, else the one focused last (`focus`). Each tab has an id of
//! its own besides, the same each time it connects (made from the
//! account, its device and its tab), which a duplicated tab is told from
//! by. A browser's name is the one the person gave it in its record
//! (playback.md#an-accounts-devices), else codes for its browser and system,
//! worded by the server in each reader's language, as are the reasons a
//! player gives for refusing a command.
//!
//! This socket carries synchronized playback plans and readings
//! ([playback.md](../../../specs/playback.md#synchronized-playback)).
//! Jellyfin apps join as targets of their own (the `jellyfin` crate's),
//! listed and controlled here like any other.

pub(crate) mod pace;
pub(crate) mod player;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use futures_util::{Sink, SinkExt};
use i18n::Text;
use playback::downloads::{Naming, OpenDevice};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use targets::{
    Browser, Capability, Command, Description, Reason, Refusal, Registration, System, TargetError, TargetKind,
    TargetState, Who,
};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::Unchecked;
use crate::error::{ApiError, ErrorCode};
use crate::language::Lang;
use crate::synchronized::browser;
use crate::{AppState, Viewer};
use pace::{BURST, Pace, Refusals, peek_command_id};
pub(crate) use player::ANSWER_WITHIN;
use player::{COMMANDS_QUEUED, Owned, SocketPlayer};

/// How often a socket checks its sign-in still holds, and pings its client.
pub const SESSION_CHECKED_EVERY: Duration = Duration::from_secs(30);
/// The close code for a sign-in that ended: the client signs in again.
pub const CLOSE_SIGNED_OUT: u16 = 4401;
/// The close code for a socket whose player another socket of the same tab
/// announced in its place: a tab that was duplicated, whose copy connects
/// again as a tab of its own.
pub const CLOSE_REPLACED: u16 = 4409;
/// A missed ping or a temporary failure to check access on reconnect.
/// The client retries the connection.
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
/// Commands a remote has sent that haven't answered yet: more are refused.
const COMMANDS_IN_FLIGHT: usize = 8;
/// How long a tab's socket still announced has to answer before a socket
/// of the same tab takes its place: one that answers is a live tab's, and
/// the newcomer is its copy.
const STILL_THERE_WITHIN: Duration = Duration::from_secs(2);
/// How long a client may take to take in one message: past it, it doesn't
/// read, and its socket is given up rather than left to hold its loop and
/// its player on the list. One that reads slowly has this long for each.
pub const SENT_WITHIN: Duration = Duration::from_secs(10);
/// How long a socket that closes is read on, dropping what comes, until its
/// connection ends. One the server closes waits so for the client's close
/// in answer: let go with the client's messages unread, the connection is
/// reset, not closed, and the client can lose what it hadn't read yet, the
/// last messages and the close's code. One the client closes is sent its
/// answer so, without which its browser takes the close for a failure.
const CLOSE_ANSWERED_WITHIN: Duration = Duration::from_secs(1);
/// The longest code a client may give for its browser or system, or a
/// reason: longer ones aren't read.
const CODE_AT_MOST: usize = 32;
/// The client's messages kept while a `hello` asks whether its tab's
/// socket is still there; past this, the socket closes.
const HELD_AT_MOST: usize = 128;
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
                "4401": "The sign-in ended",
                "4408": "The client stopped answering pings or a reconnect check was unavailable",
                "4409": "Another socket of the same tab announced its player",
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
        /// Its own id for its tab, kept while the tab is open: with it, the
        /// player's id is the same each time the tab connects, and a socket
        /// of the same tab still announced is replaced (closed with 4409).
        /// Left out, the id is new each time but the first.
        #[serde(default)]
        tab: Option<Uuid>,
        /// What it's called, where it was given a name; left out, it's
        /// worded for each reader from `browser` and `system`.
        #[serde(default)]
        name: Option<String>,
        /// Its browser, as a code; one the server doesn't know (a newer
        /// client's) is taken as none.
        #[serde(default)]
        #[schema(value_type = Option<Browser>)]
        browser: Option<String>,
        /// The system its browser runs on, as a code; one the server doesn't
        /// know is taken as none.
        #[serde(default)]
        #[schema(value_type = Option<System>)]
        system: Option<String>,
        /// What it can be told to do.
        can: Vec<Capability>,
        /// Accept scheduled plans and report against the server clock.
        #[serde(default)]
        synchronized: bool,
        #[serde(default)]
        live_sync: bool,
        #[serde(default)]
        screen_height: Option<u32>,
        #[serde(default)]
        attachment: bool,
    },
    /// The player's tab was focused or shown, after `hello`: of its
    /// browser's tabs, the one focused last that doesn't play is sent the
    /// browser's commands while none plays.
    Focus,
    Sample {
        request: Uuid,
        playback: Uuid,
        copy: Uuid,
        position_ms: Option<i64>,
        at_ms: Option<i64>,
    },
    Decline {
        session: Uuid,
        ticket: Uuid,
        playback: Uuid,
    },
    Reconnect {
        ticket: Uuid,
        playback: Uuid,
        work: Uuid,
    },
    Sync {
        reading: targets::SyncReading,
    },
    /// The player's state, after `hello`: whenever it changes, and every
    /// few seconds while it plays.
    State {
        state: TargetState,
    },
    /// Asks the server to check the sign-in now, as it does every 30
    /// seconds: after the client switched profile, so the socket switches
    /// with it (`profile`) at once.
    Check,
    /// A command for a target, answered by `done` or `error` with the same
    /// `id`.
    Command {
        /// The client's own number for the command, sent back with its
        /// answer.
        #[serde(default)]
        id: Option<u64>,
        target: Uuid,
        command: Command,
        /// The profile it's sent as: refused with `profile_switched` once
        /// the session is on another. Left out, it's the socket's.
        #[serde(default)]
        profile: Option<Uuid>,
    },
    /// The player's answer to a `command` it was sent, by that command's
    /// `id`, within 5 seconds: carried out, or why not.
    Answer {
        id: u64,
        ok: bool,
        /// Why not, as a code, which the server words for the remote; one
        /// it doesn't know is taken as none.
        #[serde(default)]
        #[schema(value_type = Option<Reason>)]
        reason: Option<String>,
        /// Why not, in the player's own words, for a reason it has no code
        /// for: shown to the remote as it is.
        #[serde(default)]
        message: Option<String>,
    },
}

/// A target as a remote sees it.
#[derive(Serialize, ToSchema, Debug, Clone)]
pub struct TargetInfo {
    id: Uuid,
    /// Its name, in the remote's language where it's worded from
    /// `browser` and `system`.
    name: String,
    /// Whether it's a player given no name, whose `name` is worded from its
    /// `browser` and `system`, or is only "A browser" where it said neither
    /// this server knows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unnamed: bool,
    /// A player's browser, where its name is worded from it and `system`
    /// (it was given none): a client may word the name itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    browser: Option<Browser>,
    /// The system a player's browser runs on, where its name is worded
    /// from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<System>,
    kind: TargetKind,
    /// What it can be told to do.
    can: Vec<Capability>,
    /// For a player, its own id for its device: a client knows its other
    /// tabs by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    device: Option<Uuid>,
    /// For a Jellyfin app, the app's name and version, as it says them
    /// ("Swiftfin 1.3"); its `name` is its device's.
    #[serde(skip_serializing_if = "Option::is_none")]
    app: Option<String>,
    /// Whether a Jellyfin app runs on a TV, by what the app says of itself.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    on_tv: bool,
    /// When a player was last used: a tab of its browser focused, shown or
    /// playing, as its browser's record keeps it
    /// (playback.md#an-accounts-devices). RFC 3339.
    #[serde(skip_serializing_if = "Option::is_none")]
    used_at: Option<String>,
    /// Whether this profile's commands reach it. A player on another
    /// profile of the account is listed, without what it plays, but can't
    /// be controlled until switching profile lands (phase 1b).
    reachable: bool,
    state: TargetState,
    /// Why the last thing it was asked to play didn't play, for people: a
    /// cast device that failed after it took the command.
    #[serde(skip_serializing_if = "Option::is_none")]
    problem: Option<String>,
    /// What its session's queue holds, for a remote's bar: where it plays
    /// a session whose queue the server holds and this profile reaches.
    /// The whole queue is read from `GET /playback/{session}/queue`.
    #[serde(skip_serializing_if = "Option::is_none")]
    queue: Option<QueueInfo>,
}

/// A target's queue, in short ([playback.md](../../../specs/playback.md#the-queue)).
#[derive(Serialize, ToSchema, Debug, Clone)]
pub(crate) struct QueueInfo {
    /// The session whose queue it is.
    session: Uuid,
    /// Goes up with every change.
    version: u64,
    /// The entries in Up next.
    count: usize,
    /// The first of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    first: Option<crate::queue::EntryAnswer>,
}

impl TargetInfo {
    /// `listed`, its words in `language`.
    pub fn new(language: Lang, mut listed: targets::Listed) -> Self {
        let problem = listed.state.problem.take().map(|why| why.render(language.0));
        let description = listed.description;
        let worded = description.name.is_empty() && description.kind == TargetKind::Player;
        Self {
            id: listed.id,
            name: description.worded(language.0),
            unnamed: worded,
            browser: description.browser.filter(|_| worded),
            system: description.system.filter(|_| worded),
            kind: description.kind,
            can: description.can,
            device: description.device,
            app: description.app,
            on_tv: description.on_tv,
            used_at: listed.used.map(context::time::rfc3339),
            reachable: listed.reachable,
            state: listed.state,
            problem,
            queue: None,
        }
    }

    /// With its session's queue, where `who` reaches it and the queue is
    /// its profile's: a cast device another profile casts to shows none,
    /// as its titles are that profile's to see.
    fn with_queue(mut self, state: &AppState, who: &Who) -> Self {
        let Some(playback) = state.playback.get() else { return self };
        let session = state.targets.session_of(who, self.id).filter(|s| playback.queue_owner(*s) == Some(who.profile));
        self.queue = session.and_then(|s| playback.queue_summary(s)).map(|q| QueueInfo {
            session: q.session,
            version: q.version,
            count: q.count,
            first: q.first.as_ref().map(crate::queue::entry_answer),
        });
        self
    }
}

/// A message to a client.
#[derive(Serialize, ToSchema, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RemoteOut {
    Sample {
        request: Uuid,
        playback: Uuid,
        copy: Uuid,
    },
    Detached {
        ticket: Uuid,
        playback: Uuid,
    },
    /// Every target the profile sees, by name: first, and again whenever
    /// the client may have missed a change.
    Targets {
        targets: Vec<TargetInfo>,
    },
    /// A target that came, or whose state changed.
    Target {
        target: Box<TargetInfo>,
    },
    /// A target that went.
    TargetGone {
        id: Uuid,
    },
    /// This client is listed as the player `id`, its browser's (the same
    /// for each of the browser's tabs): its `hello` was taken.
    Announced {
        id: Uuid,
        /// The server's clock, as for `command`.
        at_ms: u64,
    },
    /// A command for this client, as a player: it sends `answer` with this
    /// `id`.
    Command {
        id: u64,
        command: Command,
        /// How long after it was sent the player may still carry it out:
        /// after, its sender was told it wasn't, and the player answers
        /// `too_late` instead.
        within_ms: u64,
        /// The server's clock as it was sent, in milliseconds from when the
        /// socket opened. Only how two of them differ means anything: a
        /// player tells how late a command came by how much later than its
        /// quickest message it came, against its own clock.
        at_ms: u64,
    },
    /// The socket's clock, sent to a player at each check (every 30
    /// seconds), as for `command`.
    Clock {
        at_ms: u64,
    },
    Sync {
        plan: targets::SyncPlan,
    },
    /// The socket's session switched profile: this client is now `profile`
    /// (its player too, under the same id), and `targets` follows, as the
    /// new profile sees them.
    Profile {
        profile: Uuid,
    },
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
        /// For `too_many_requests` where the server knows: the seconds to
        /// wait before trying again, as HTTP's `Retry-After`.
        #[serde(skip_serializing_if = "Option::is_none")]
        retry_after_s: Option<u64>,
        /// Why, where HTTP's `details.reason` says it: `stopped`, for a
        /// `cast_failed` its caster stopped.
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<&'static str>,
    },
}

impl RemoteOut {
    /// A refusal, its words in the socket's `language` (chosen as it
    /// opened, as a request's is).
    fn error(language: Lang, id: Option<u64>, code: ErrorCode, message: impl Into<Text>) -> Self {
        Self::Error { id, code, message: message.into().render(language.0), retry_after_s: None, reason: None }
    }

    pub fn refused(language: Lang, id: Option<u64>, err: &TargetError) -> Self {
        let mut retry_after_s = None;
        let mut reason = None;
        let (code, message) = match err {
            TargetError::NotFound => (ErrorCode::NotFound, Text::new("remote.notThere")),
            TargetError::OtherProfile | TargetError::Switched => {
                (ErrorCode::OtherProfile, Text::new("remote.otherProfile"))
            }
            TargetError::NotSupported(_) => (ErrorCode::NotSupported, Text::new("remote.notSupported")),
            TargetError::Gone | TargetError::Lost => (ErrorCode::Gone, Text::new("remote.wentAway")),
            TargetError::Busy => (ErrorCode::Unavailable, Text::new("remote.busy")),
            TargetError::NoAnswer => (ErrorCode::Unavailable, Text::new("remote.noAnswer")),
            TargetError::Refused => (ErrorCode::Unavailable, Text::new("remote.refused")),
            TargetError::PairingNeeded => (ErrorCode::PairingNeeded, Text::new("remote.pairingNeeded")),
            TargetError::Unreachable => (ErrorCode::CastUnreachable, Text::new("remote.castUnreachable")),
            TargetError::NotPlayable => (ErrorCode::NotCastable, Text::new("remote.notCastable")),
            TargetError::Said(refusal, why) => {
                let code = match refusal {
                    Refusal::NotFound => ErrorCode::NotFound,
                    Refusal::NotSupported => ErrorCode::NotSupported,
                    Refusal::NotNow => ErrorCode::Conflict,
                    Refusal::NotAllowed => ErrorCode::Forbidden,
                    Refusal::Failed => ErrorCode::CastFailed,
                    Refusal::Stopped => {
                        reason = Some("stopped");
                        ErrorCode::CastFailed
                    }
                    Refusal::TooMany(wait) => {
                        let seconds = wait.as_secs() + u64::from(wait.subsec_nanos() > 0);
                        retry_after_s = Some(seconds.max(1));
                        ErrorCode::TooManyRequests
                    }
                    Refusal::Broken => ErrorCode::Internal,
                };
                (code, why.clone())
            }
            TargetError::Because(Reason::NothingPlays) => {
                (ErrorCode::Conflict, Text::new("remote.reason.nothingPlays"))
            }
            TargetError::Because(Reason::CantNow) => (ErrorCode::Unavailable, Text::new("remote.refused")),
            // The player was told too late: as if it hadn't answered.
            TargetError::Because(Reason::TooLate) => (ErrorCode::Unavailable, Text::new("remote.noAnswer")),
            // What the player said, as it said it.
            TargetError::Failed(why) => {
                return Self::Error {
                    id,
                    code: ErrorCode::Unavailable,
                    message: why.clone(),
                    retry_after_s: None,
                    reason: None,
                };
            }
        };
        let mut out = Self::error(language, id, code, message);
        if let Self::Error { retry_after_s: retry, reason: why, .. } = &mut out {
            (*retry, *why) = (retry_after_s, reason);
        }
        out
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

/// Whether a browser's request comes from the page this server serves: a
/// WebSocket isn't held to the same origin, so another site's page could
/// otherwise open one with the session's cookie. A request without
/// `Origin` isn't a browser's page. Behind a named proxy that rewrites
/// `Host`, the address asked for is the one it forwards (`X-Forwarded-Host`
/// or `Forwarded`'s `host=`, [`proxies::Client`]); from anyone else those
/// headers aren't read.
pub fn same_origin(headers: &HeaderMap, asked: &proxies::Client) -> bool {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let Some((scheme, origin)) = origin.to_str().ok().and_then(|o| o.split_once("://")) else {
        return false;
    };
    let origin = without_default_port(scheme, origin);
    let hosts = [headers.get(header::HOST).and_then(|v| v.to_str().ok()), asked.host.as_deref()];
    hosts.into_iter().flatten().any(|host| without_default_port(scheme, host).eq_ignore_ascii_case(origin))
}

/// The remote control socket (upgraded from `GET`): players announce
/// themselves and report their state; remotes list the account's players
/// and send them commands. Messages are JSON, each with a `type`: the
/// client's are `RemoteIn`, the server's `RemoteOut` (`x-websockets`).
///
/// Only the account's own players are listed and reached; of those, a
/// player on another profile is listed but refused (`other_profile`)
/// until switching profile lands. A session that switches profile switches
/// its sockets in place (`profile`). The socket closes with code 4401 when
/// the sign-in ends, 4408 for missed pings or an unavailable reconnect check, 4409 when
/// another socket of its tab announced the player in its place, and 1001
/// when the server stops.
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
    asked: proxies::Client,
    headers: HeaderMap,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    // Told from before it's checked: a sign-in ending meanwhile isn't missed.
    let ended = state.accounts.sign_ins_ended();
    let Some(viewer) = state.auth.viewer(&headers).await else {
        return ApiError::unauthorized().into_response();
    };
    if !same_origin(&headers, &asked) {
        return ApiError::new(ErrorCode::Forbidden, "remote.notFromThisServer").into_response();
    }
    let Ok(upgrade) = upgrade else {
        return ApiError::new(ErrorCode::BadRequest, "remote.notAWebSocket").into_response();
    };
    upgrade
        .max_message_size(MESSAGE_AT_MOST)
        .on_upgrade(move |socket| Remote::new(state, headers, viewer, language, ended, asked).run(socket))
}

/// One socket's side.
struct Remote {
    client: proxies::Client,
    state: AppState,
    /// The upgrade's headers, to check its sign-in again.
    headers: HeaderMap,
    viewer: Viewer,
    who: Who,
    /// The language its refusals and targets' words are in, chosen as it
    /// opened and again, as a request's is, as its session switches
    /// profile and as profiles' languages change.
    language: Lang,
    /// This client as a player, once it said `hello`.
    player: Option<(Registration, Arc<SocketPlayer>)>,
    plans: watch::Receiver<Option<targets::SyncPlan>>,
    ticket: Option<Uuid>,
    attachment: Option<(Uuid, Uuid)>,
    probes: Option<mpsc::Receiver<browser::Query>>,
    query: Option<browser::Query>,
    revoked: bool,
    /// The targets this client was told of, so it's told when one goes.
    shown: HashSet<Uuid>,
    pace: Pace,
    refused: Refusals,
    /// Checks since anything came from the client.
    silent: u32,
    /// When it opened, on the server's clock: its own clock's start
    /// (`at_ms`).
    opened: Duration,
    /// What's said before what comes next: a switch of profile's messages.
    outbox: Vec<RemoteOut>,
    /// Since when its sign-in couldn't be checked.
    unchecked: Unchecked,
    /// Told as sign-ins end ([`accounts::Accounts::sign_ins_ended`]).
    ended: watch::Receiver<()>,
}

/// What a socket does next.
enum Next {
    Carry,
    /// Says this, then carries on.
    Say(Box<RemoteOut>),
    Close(u16, &'static str),
    /// The client closed it: the close is answered.
    Closed,
    /// Asks the socket that announced this `hello`'s tab whether it's
    /// still there, carrying on meanwhile, then announces it or closes.
    Ask(Box<Asking>),
}

/// A `hello` whose tab's id is taken, waiting to learn whether the socket
/// that took it is still there.
struct Asking {
    hello: Hello,
    stable: Uuid,
}

/// Whether the socket that took a tab's id answered.
type Answered = std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send>>;

impl Next {
    fn say(out: RemoteOut) -> Self {
        Self::Say(Box::new(out))
    }
}

impl Remote {
    fn new(
        state: AppState,
        headers: HeaderMap,
        viewer: Viewer,
        language: Lang,
        ended: watch::Receiver<()>,
        client: proxies::Client,
    ) -> Self {
        let now = state.context.clock().elapsed();
        Self {
            state,
            client,
            headers,
            who: Who { account: viewer.account, profile: viewer.profile },
            viewer,
            language,
            player: None,
            plans: watch::channel(None).1,
            ticket: None,
            attachment: None,
            probes: None,
            query: None,
            revoked: false,
            shown: HashSet::new(),
            pace: Pace { tokens: BURST, at: now },
            refused: Refusals::default(),
            silent: 0,
            opened: now,
            outbox: Vec::new(),
            unchecked: Unchecked::default(),
            ended,
        }
    }

    /// The socket's clock, as `at_ms` gives it.
    fn at_ms(&self) -> u64 {
        let since = self.state.context.clock().elapsed().saturating_sub(self.opened);
        u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
    }

    async fn run(mut self, mut socket: WebSocket) {
        let mut changes = self.state.targets.changes();
        let mut stopping = self.state.stopping.subscribe();
        let mut languages = self.state.hub.languages_changes();
        let (commands, mut for_me) = mpsc::channel(COMMANDS_QUEUED);
        let mut answers: JoinSet<RemoteOut> = JoinSet::new();
        let mut check = tokio::time::interval(self.state.session_check());
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        check.reset();

        let first = self.everything();
        if !send(&mut socket, &first).await {
            return;
        }
        // A `hello` asking whether its tab's socket is still there: the
        // client's messages wait, in order, until it's known (`held`); the
        // rest carries on, a close and pongs among it.
        let mut asking: Option<(Box<Asking>, Answered)> = None;
        let mut held: VecDeque<Message> = VecDeque::new();
        loop {
            let me = self.player.as_ref().map(|(_, player)| player.clone());
            let waiting = if asking.is_none() { held.pop_front() } else { None };
            let next = if let Some(message) = waiting {
                self.heard_from_client(message, me.as_ref(), &commands, &mut answers).await
            } else {
                tokio::select! {
                answered = async {
                    match asking.as_mut() {
                        Some((_, answered)) => answered.await,
                        None => std::future::pending().await,
                    }
                } => match asking.take() {
                    // A live tab's: this is its copy, closed to come back as
                    // a tab of its own.
                    Some(_) if answered => Next::Close(CLOSE_REPLACED, "Another tab has this tab's id."),
                    // The socket it would replace may have gone meanwhile:
                    // then it replaces none, and counts as a new player.
                    Some((pending, _)) => {
                        let replacing = self.state.targets.taken(pending.stable);
                        self.announce(pending.hello, pending.stable, replacing, &commands)
                    }
                    None => Next::Carry,
                },
                message = socket.recv() => match message {
                    Some(Ok(message @ (Message::Text(_) | Message::Binary(_)))) if asking.is_some() => {
                        self.silent = 0;
                        if held.len() >= HELD_AT_MOST {
                            Next::Close(CLOSE_POLICY, "Too many messages.")
                        } else {
                            held.push_back(message);
                            Next::Carry
                        }
                    }
                    Some(Ok(message)) => self.heard_from_client(message, me.as_ref(), &commands, &mut answers).await,
                    None | Some(Err(_)) => return,
                },
                // A command its sender gave up waiting for isn't sent: the
                // sender was told it wasn't carried out. One sent says how
                // long it may still be carried out.
                Some((id, command)) = for_me.recv() => match me.as_ref().and_then(|player| player.pass(id)) {
                    Some(within) => Next::say(RemoteOut::Command {
                        id,
                        command,
                        within_ms: u64::try_from(within.as_millis()).unwrap_or(u64::MAX),
                        at_ms: self.at_ms(),
                    }),
                    None => Next::Carry,
                },
                () = async {
                    match &me {
                        Some(player) => player.replaced.notified().await,
                        None => std::future::pending().await,
                    }
                } => Next::Close(CLOSE_REPLACED, "Another connection of this tab took its place."),
                () = async {
                    match &me {
                        Some(player) => player.probe.notified().await,
                        None => std::future::pending().await,
                    }
                } => if send_within(&mut socket, Message::Ping(Default::default())).await {
                    Next::Carry
                } else {
                    return;
                },
                Some(query) = async { match &mut self.probes {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }} => {
                    let out = RemoteOut::Sample {request:query.request,playback:query.source.media,copy:query.source.copy};
                    self.query = Some(query);
                    Next::say(out)
                }
                Ok(()) = self.plans.changed() => self.plan().await,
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
                Ok(()) = self.ended.changed() => self.still_signed_in(false).await,
                // A profile's languages changed, the server's maybe: this
                // one's words are chosen again, and the targets worded anew.
                Ok(()) = languages.changed() => {
                    let language = crate::language::choose(&self.state, &self.headers).await;
                    if language == self.language {
                        Next::Carry
                    } else {
                        self.language = language;
                        Next::say(self.everything())
                    }
                }
                () = async { let _ = stopping.wait_for(|&stop| stop).await; } => Next::Close(CLOSE_GOING_AWAY, "The server is stopping."),
                }
            };
            for out in std::mem::take(&mut self.outbox) {
                if !send(&mut socket, &out).await {
                    return;
                }
            }
            match next {
                Next::Carry => {}
                Next::Say(out) => {
                    let out = *out;
                    if !send(&mut socket, &out).await {
                        return;
                    }
                }
                Next::Close(code, reason) => {
                    // Dropping the registration takes the player off the
                    // list, whatever the client does now; answers still
                    // being waited for are of no use.
                    drop(self);
                    drop(answers);
                    let frame = CloseFrame { code, reason: Utf8Bytes::from_static(reason) };
                    if send_within(&mut socket, Message::Close(Some(frame))).await {
                        read_out(&mut socket).await;
                    }
                    return;
                }
                Next::Closed => {
                    drop(self);
                    drop(answers);
                    return read_out(&mut socket).await;
                }
                Next::Ask(pending) => {
                    let targets = self.state.targets.clone();
                    let stable = pending.stable;
                    let answered: Answered = Box::pin(async move { targets.answers(stable, STILL_THERE_WITHIN).await });
                    asking = Some((pending, answered));
                }
            }
        }
    }

    /// Only the socket selected for the session receives its ticket.
    /// Verify the sign-in and title again before revealing a new work.
    async fn plan(&mut self) -> Next {
        let Some(plan) = self.plans.borrow_and_update().clone() else { return Next::Carry };
        if let Some(work) = plan.work.or_else(|| plan.live.as_ref().map(|l| l.channel))
            && plan.ticket != self.ticket
        {
            let who = self.who;
            if let close @ Next::Close(..) = self.still_signed_in(false).await {
                return close;
            }
            // Never reveal a title on an unchecked session. A profile
            // switch replaces the receiver. Retry transient errors on
            // the next successful socket check.
            if self.who != who
                || self.unchecked.pending()
                || if plan.live.is_some() {
                    crate::synchronized::live::allowed(&self.state, self.viewer, work).await.is_err()
                } else {
                    crate::profile_limits::seen(&self.state, &self.viewer, work).await.is_err()
                }
            {
                return Next::Carry;
            }
            if self.plans.has_changed().unwrap_or(true) {
                return Next::Carry;
            }
        }
        self.ticket = plan.ticket;
        Next::say(RemoteOut::Sync { plan })
    }

    /// What the client sent.
    async fn heard_from_client(
        &mut self,
        message: Message,
        me: Option<&Arc<SocketPlayer>>,
        commands: &mpsc::Sender<(u64, Command)>,
        answers: &mut JoinSet<RemoteOut>,
    ) -> Next {
        self.silent = 0;
        // Only a pong answers the ping that asks whether it's still there:
        // a message the page sent before it went doesn't.
        if let Some(player) = me.filter(|_| matches!(message, Message::Pong(_))) {
            player.heard.notify_waiters();
        }
        match message {
            Message::Text(text) => self.message(&text, commands, answers).await,
            Message::Binary(_) => self.paced(None).unwrap_or_else(|| {
                Next::say(RemoteOut::error(self.language, None, ErrorCode::BadRequest, "remote.notText"))
            }),
            Message::Close(_) => Next::Closed,
            // Pings are answered by the socket itself.
            Message::Ping(_) | Message::Pong(_) => Next::Carry,
        }
    }

    /// Every target this client sees, noted as shown.
    fn everything(&mut self) -> RemoteOut {
        let listed = self.state.targets.list(&self.who);
        self.shown = listed.iter().map(|l| l.id).collect();
        let mut targets: Vec<TargetInfo> =
            listed.into_iter().map(|l| TargetInfo::new(self.language, l).with_queue(&self.state, &self.who)).collect();
        // By name as this client reads it: a player's is worded for it.
        targets.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        RemoteOut::Targets { targets }
    }

    /// What this client is told of a change to `id`: the target as it is
    /// now, or that it went from what this client sees.
    fn changed(&mut self, id: Uuid) -> Option<RemoteOut> {
        match self.state.targets.find(&self.who, id) {
            Some(listed) => {
                self.shown.insert(id);
                let info = TargetInfo::new(self.language, listed).with_queue(&self.state, &self.who);
                Some(RemoteOut::Target { target: Box::new(info) })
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
        if !self.unchecked.pending() && self.plans.borrow().as_ref().is_some_and(|p| p.ticket != self.ticket) {
            self.plans.mark_changed();
        }
        self.silent += 1;
        if self.silent >= SILENT_CHECKS || !send_within(socket, Message::Ping(Default::default())).await {
            return Next::Close(CLOSE_NO_ANSWER, "No answer.");
        }
        // A player is told the socket's clock now and then, so it always
        // has a recent message to tell a late command by.
        if self.player.is_some() { Next::say(RemoteOut::Clock { at_ms: self.at_ms() }) } else { Next::Carry }
    }

    /// Whether the sign-in still holds, as the same account; switched to
    /// its profile where the session switched. A sign-in that can't be
    /// checked now is taken as holding until the next check, until it's
    /// gone unchecked [`crate::auth::UNCHECKED_AT_MOST`]. `used`: for what
    /// the client asked (`hello`, `command`), which counts as using the
    /// session, as a request does; the timed check doesn't, so an idle tab
    /// doesn't keep a session alive.
    async fn still_signed_in(&mut self, used: bool) -> Next {
        let found = self.state.auth.check(&self.headers, used).await;
        if found.is_ok() {
            self.unchecked.checked();
        }
        match found {
            Err(()) if self.unchecked.failed(self.state.context.clock().elapsed()) => {
                Next::Close(CLOSE_SIGNED_OUT, "The sign-in can't be checked.")
            }
            Err(()) => Next::Carry,
            Ok(Some(now)) if now.account == self.viewer.account => {
                if now.profile != self.viewer.profile {
                    // Chosen again, as a request's is (`language::choose`):
                    // the profile's languages first.
                    self.language = crate::language::choose(&self.state, &self.headers).await;
                    self.switch(now);
                }
                self.viewer = now;
                Next::Carry
            }
            Ok(_) => {
                self.revoked = true;
                Next::Close(CLOSE_SIGNED_OUT, "Signed out.")
            }
        }
    }

    /// The session switched to `now`'s profile: the socket, and its player
    /// under the same id, are the new profile's from here, and the client
    /// is told, then sent the targets as the new profile sees them.
    fn switch(&mut self, now: Viewer) {
        self.who = Who { account: now.account, profile: now.profile };
        if let Some((registration, player)) = &self.player {
            let link = player.link();
            if let Some(link) = link {
                browser::lost(&self.state, &link, true);
            }
            self.query = None;
            self.probes = None;
            // Drop the old receive end even if the profile switches back
            // before the next tick. Never transfer a plan across profiles.
            if let Some(plans) = player.switch(self.who) {
                self.plans = plans;
                self.ticket = None;
                if let Some((sign_in, tab)) = self.attachment {
                    self.probes = self.state.synchronized.browsers.register(self.who, sign_in, tab, player);
                }
            }
            registration.changed();
        }
        self.outbox.push(RemoteOut::Profile { profile: now.profile });
        let everything = self.everything();
        self.outbox.push(everything);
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
            RemoteIn::Hello {
                device,
                tab,
                name,
                browser,
                system,
                can,
                synchronized,
                live_sync,
                screen_height,
                attachment,
            } => {
                match self.still_signed_in(true).await {
                    Next::Carry => {
                        let code = |code: Option<String>| code.filter(|c| c.len() <= CODE_AT_MOST);
                        let mut hello = Hello {
                            device,
                            tab,
                            name: targets::cut(name.unwrap_or_default().trim().to_owned()),
                            browser: code(browser).as_deref().and_then(Browser::of),
                            system: code(system).as_deref().and_then(System::of),
                            synchronized,
                            live_sync,
                            screen_height,
                            sign_in: if attachment && synchronized && tab.is_some() && can.contains(&Capability::Play) {
                                self.state
                                    .auth
                                    .signed_in(&self.headers)
                                    .await
                                    .filter(|(v, _)| *v == self.viewer)
                                    .and_then(|(_, id)| id)
                            } else {
                                None
                            },
                            can,
                            used: 0,
                            naming: None,
                            open: None,
                        };
                        if self.player.is_none() {
                            // Open before it's recorded, so its record stays.
                            let open = |d: &playback::Downloads| d.device_open(self.who.account, device);
                            hello.open = self.state.downloads.get().map(open);
                            let record = self.connected(&hello).await;
                            let now = self.state.context.now_ms();
                            hello.used = record.as_ref().map_or(0, |r| r.seen.min(now));
                            hello.naming = record.map(|r| r.naming);
                        }
                        self.hello(hello, commands)
                    }
                    close => close,
                }
            }
            RemoteIn::Sample { request, playback, copy, at_ms, position_ms } => {
                if self
                    .query
                    .as_ref()
                    .is_some_and(|q| q.request == request && q.source.media == playback && q.source.copy == copy)
                {
                    if let close @ Next::Close(..) = self.still_signed_in(false).await {
                        return close;
                    }
                    if !self.unchecked.pending()
                        && let Some(q) = self.query.take()
                        && let (Some(at_ms), Some(position_ms)) = (at_ms, position_ms)
                    {
                        let _ = q.answer.send((at_ms, position_ms));
                    }
                }
                Next::Carry
            }
            RemoteIn::Decline { session, ticket, playback } => {
                if let Some(link) = self.player.as_ref().and_then(|(_, p)| p.link()) {
                    browser::decline(&self.state, &link, session, ticket, playback);
                }
                Next::Carry
            }
            RemoteIn::Reconnect { ticket, playback, work } => {
                if let close @ Next::Close(..) = self.still_signed_in(false).await {
                    return close;
                }
                let link = self.player.as_ref().and_then(|(_, p)| p.link());
                if self.unchecked.pending() {
                    return Next::Close(CLOSE_NO_ANSWER, "Please reconnect.");
                }
                if let Err(error) = crate::profile_limits::seen(&self.state, &self.viewer, work).await {
                    if error.status() == axum::http::StatusCode::NOT_FOUND {
                        return Next::say(RemoteOut::Detached { ticket, playback });
                    }
                    return Next::Close(CLOSE_NO_ANSWER, "Please reconnect.");
                }
                if let Some(link) = link
                    && browser::reconnect(&self.state, self.viewer, &link, ticket, playback, work)
                {
                    return Next::Carry;
                }
                Next::say(RemoteOut::Detached { ticket, playback })
            }
            RemoteIn::Sync { reading } => {
                let link = self.player.as_ref().and_then(|(_, p)| p.link());
                if let Some(link) = link {
                    crate::synchronized::reading(&self.state, self.viewer, &link, reading).await;
                }
                Next::Carry
            }
            RemoteIn::Focus => {
                let Some((registration, player)) = &self.player else {
                    return Next::say(RemoteOut::error(
                        self.language,
                        None,
                        ErrorCode::BadRequest,
                        "remote.helloFirst",
                    ));
                };
                if player.focus() {
                    registration.changed();
                    self.seen_now();
                }
                Next::Carry
            }
            RemoteIn::State { state } => self.report(state),
            RemoteIn::Check => self.still_signed_in(false).await,
            RemoteIn::Answer { id, ok, reason, message } => {
                if let Some((_, player)) = &self.player {
                    let reason = reason.filter(|r| r.len() <= CODE_AT_MOST).as_deref().and_then(Reason::of);
                    let answer = if ok {
                        Ok(())
                    } else if let Some(reason) = reason {
                        Err(TargetError::Because(reason))
                    } else {
                        let why = message.map(|m| targets::cut(m.trim().to_owned())).filter(|m| !m.is_empty());
                        Err(why.map_or(TargetError::Refused, TargetError::Failed))
                    };
                    player.answered(id, answer);
                }
                Next::Carry
            }
            RemoteIn::Command { id, target, command, profile } => {
                let asked_as = profile.unwrap_or(self.viewer.profile);
                if let close @ Next::Close(..) = self.still_signed_in(true).await {
                    return close;
                }
                // Sent before the client heard of a switch: the command was
                // the profile's before.
                if self.viewer.profile != asked_as {
                    let refused = ApiError::profile_switched();
                    return Next::say(RemoteOut::error(self.language, id, refused.code, refused.message));
                }
                if answers.len() >= COMMANDS_IN_FLIGHT {
                    return Next::say(RemoteOut::error(
                        self.language,
                        id,
                        ErrorCode::TooManyRequests,
                        "remote.tooManyCommands",
                    ));
                }
                // A remote's command touches what the target plays:
                // autoplay's run starts again.
                if let (Some(playback), Some(session)) =
                    (self.state.playback.get(), self.state.targets.session_of(&self.who, target))
                {
                    playback.queue_touched_session(session);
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

    /// The browser saying `hello`, in the account's devices
    /// (playback.md#an-accounts-devices): recorded as it connects, with its
    /// own name as it gives one or the server words it ("Chrome on Mac").
    /// Its record, with the name the person gave it and when it was last
    /// used; `None` where it isn't recorded, or can't be read now.
    async fn connected(&self, hello: &Hello) -> Option<playback::downloads::Connected> {
        let downloads = self.state.downloads.get()?;
        let own = if hello.name.is_empty() {
            crate::history::worded_browser(&self.state, hello.browser, hello.system).await
        } else {
            hello.name.clone()
        };
        downloads
            .browser_connected(self.who.account, hello.device, &own)
            .await
            .inspect_err(|err| tracing::warn!("a browser connecting can't be recorded: {err}"))
            .ok()
            .flatten()
    }

    /// This player's browser was used now, and that moved far enough to
    /// say: its record says so too, without holding the socket up.
    fn seen_now(&self) {
        let (Some((_, player)), Some(downloads)) = (&self.player, self.state.downloads.get()) else { return };
        let Some(device) = player.owned().description.device else { return };
        let (downloads, account, at) = (downloads.clone(), self.who.account, player.used.load(Ordering::Relaxed));
        tokio::spawn(async move {
            if let Err(err) = downloads.browser_used(account, device, at).await {
                tracing::warn!("when a browser was last used can't be kept: {err}");
            }
        });
    }

    fn hello(&mut self, hello: Hello, commands: &mpsc::Sender<(u64, Command)>) -> Next {
        if self.player.is_some() {
            return Next::say(RemoteOut::error(self.language, None, ErrorCode::Conflict, "remote.alreadyAnnounced"));
        }
        // The same id each time the tab connects. A socket of the tab still
        // announced that answers is a live tab's, so this is its copy (a
        // duplicated tab), closed to come back as a tab of its own; one
        // that doesn't is one the tab left, and is replaced. Without a tab,
        // the device's id while it's free.
        // The ask takes up to STILL_THERE_WITHIN, only when its tab's id is
        // taken; the socket carries on meanwhile (`run`).
        let stable = player_id(self.who.account, hello.device, hello.tab);
        if hello.tab.is_some() && self.state.targets.taken(stable) {
            return Next::Ask(Box::new(Asking { hello, stable }));
        }
        self.announce(hello, stable, false, commands)
    }

    /// Announces this client as a player under `stable`, or a new id
    /// where it has no tab and the device's is taken; `replacing` the
    /// socket its tab left.
    fn announce(
        &mut self,
        hello: Hello,
        stable: Uuid,
        replacing: bool,
        commands: &mpsc::Sender<(u64, Command)>,
    ) -> Next {
        if self.state.targets.players(&self.who) >= PLAYERS_AT_MOST && !replacing {
            return Next::say(RemoteOut::error(
                self.language,
                None,
                ErrorCode::Conflict,
                Text::new("remote.tooManyPlayers").with("most", PLAYERS_AT_MOST),
            ));
        }
        let mut can = hello.can;
        can.sort_by_key(|c| *c as u8);
        can.dedup();
        // No name is kept as none: each reader words one in their language.
        let name = hello.name;
        let player = Arc::new(SocketPlayer {
            owned: Mutex::new(Owned {
                owner: self.who,
                synchronization: hello.synchronized.then(|| {
                    let (plans, receiver) = watch::channel(None);
                    self.plans = receiver;
                    targets::SyncLink {
                        live: (hello.live_sync
                            && [Capability::Play, Capability::Pause, Capability::Seek, Capability::Stop]
                                .iter()
                                .all(|c| can.contains(c)))
                        .then_some(targets::LiveBrowser {
                            height: hello.screen_height.filter(|h| *h > 0),
                            address: self.client.address,
                            path_home: self.client.path_home,
                            sign_in: hello.sign_in,
                        }),
                        device: hello.device,
                        plans,
                    }
                }),
                description: Description {
                    name,
                    kind: TargetKind::Player,
                    can,
                    profile: Some(self.who.profile),
                    device: Some(hello.device),
                    browser: hello.browser,
                    system: hello.system,
                    app: None,
                    on_tv: false,
                },
            }),
            state: Mutex::new(TargetState::default()),
            commands: commands.clone(),
            replaced: tokio::sync::Notify::new(),
            probe: tokio::sync::Notify::new(),
            heard: tokio::sync::Notify::new(),
            gone: tokio::sync::Notify::new(),
            ended: std::sync::atomic::AtomicBool::new(false),
            waiting: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            context: self.state.context.clone(),
            answer_within: self.state.answer_within(),
            api: player::Coordinator(Arc::downgrade(&self.state.0)),
            browser: browser_id(self.who.account, hello.device),
            device: targets::AccountDevice { account: self.who.account, id: hello.device, app: false },
            focused: AtomicU64::new(0),
            used: AtomicI64::new(hello.used),
            used_told: AtomicI64::new(hello.used),
            _open: hello.open,
        });
        let targets = &self.state.targets;
        let registration = if hello.tab.is_some() {
            targets.add(stable, player.clone())
        } else {
            targets
                .add_if_free(stable, player.clone())
                .unwrap_or_else(|| targets.add(self.state.context.new_id(), player.clone()))
        };
        let link = player.link();
        if let (Some(sign_in), Some(tab), Some(link)) = (hello.sign_in, hello.tab, link) {
            self.attachment = Some((sign_in, tab));
            if let Some(playback) = self.state.playback.get() {
                playback.replace_socket(playback::Who { profile: self.who.profile, device: link.device }, sign_in, tab);
            }
            self.probes = self.state.synchronized.browsers.register(self.who, sign_in, tab, &player);
        }
        let device = player.device;
        if let Some(naming) = hello.naming {
            targets.name_device(device, naming.chosen, naming.version);
        }
        // Read again now its tab is there: a naming since the first read,
        // while it had none, was told to no one.
        if let Some(downloads) = self.state.downloads.get() {
            let (downloads, targets) = (downloads.clone(), targets.clone());
            tokio::spawn(async move {
                match downloads.naming(device.account, device.id, device.app).await {
                    Ok(naming) => targets.name_device(device, naming.chosen, naming.version),
                    Err(err) => tracing::warn!("a browser's name can't be read: {err}"),
                }
            });
        }
        let id = player.browser;
        self.player = Some((registration, player));
        Next::say(RemoteOut::Announced { id, at_ms: self.at_ms() })
    }

    fn report(&mut self, state: TargetState) -> Next {
        let Some((registration, player)) = &self.player else {
            return Next::say(RemoteOut::error(self.language, None, ErrorCode::BadRequest, "remote.helloFirst"));
        };
        let state = state.bounded();
        if self.query.as_ref().is_some_and(|q| {
            state.playing != targets::Playing::Playing || state.work != Some(q.source.work) || state.channel.is_some()
        }) {
            self.query = None;
        }
        // Remotes are told when it was last used, now and then, even when
        // what it plays is the same.
        let used = state.playing != targets::Playing::Idle && player.use_now();
        let mut held = player.state.lock().unwrap_or_else(PoisonError::into_inner);
        let changed = *held != state;
        if changed {
            *held = state;
        }
        drop(held);
        if changed || used {
            registration.changed();
        }
        if used {
            self.seen_now();
        }
        Next::Carry
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        // Commands still waiting on this player's answer never get one,
        // and a socket of its tab asking whether it's there learns it isn't.
        if let Some((_, player)) = &self.player {
            let link = player.link();
            if self.probes.is_some()
                && let Some(link) = link
            {
                browser::lost(&self.state, &link, self.revoked);
            }
            player.went();
            player.ended.store(true, Ordering::SeqCst);
            player.gone.notify_waiters();
        }
    }
}

/// What a `hello` says, read.
struct Hello {
    screen_height: Option<u32>,
    live_sync: bool,
    sign_in: Option<Uuid>,
    synchronized: bool,
    device: Uuid,
    tab: Option<Uuid>,
    name: String,
    browser: Option<Browser>,
    system: Option<System>,
    can: Vec<Capability>,
    /// When its browser was last used, in milliseconds since 1970, as its
    /// record says; 0 for unknown.
    used: i64,
    /// The name the person gave its browser, as its record said.
    naming: Option<Naming>,
    /// Its tab, open for its browser's record; kept with its player.
    open: Option<OpenDevice>,
}

/// A browser's id, which its tabs are listed and reached by: the same for
/// the same account and device, and never a tab's, another account's or a
/// cast device's.
pub(crate) fn browser_id(account: Uuid, device: Uuid) -> Uuid {
    derived_id(b"bosh browser\0", &[account, device])
}

/// A player's id: the same for the same account, device and tab, and never
/// another account's or a cast device's.
pub fn player_id(account: Uuid, device: Uuid, tab: Option<Uuid>) -> Uuid {
    match tab {
        Some(tab) => derived_id(b"bosh player\0", &[account, device, tab]),
        None => derived_id(b"bosh player\0", &[account, device]),
    }
}

/// An id made from `tag` and `parts`: the same for the same, and another
/// tag's never.
fn derived_id(tag: &[u8], parts: &[Uuid]) -> Uuid {
    let digest = parts.iter().fold(Sha256::new().chain_update(tag), |d, part| d.chain_update(part.as_bytes()));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest.finalize()[..16]);
    uuid::Builder::from_custom_bytes(bytes).into_uuid()
}

/// Reads `socket` on, dropping what comes, until its connection ends
/// ([`CLOSE_ANSWERED_WITHIN`] at most): reading sends the answer to a close
/// the client sent.
async fn read_out(socket: &mut WebSocket) {
    let read = async { while let Some(Ok(_)) = socket.recv().await {} };
    let _ = tokio::time::timeout(CLOSE_ANSWERED_WITHIN, read).await;
}

/// Sends `message`; false when the socket is gone or its client doesn't
/// take it in within [`SENT_WITHIN`].
pub async fn send_within<S: Sink<Message> + Unpin>(socket: &mut S, message: Message) -> bool {
    matches!(tokio::time::timeout(SENT_WITHIN, socket.send(message)).await, Ok(Ok(())))
}

/// [`send_within`], for `message` as JSON.
async fn send(socket: &mut WebSocket, message: &RemoteOut) -> bool {
    match serde_json::to_string(message) {
        Ok(text) => send_within(socket, Message::Text(text.into())).await,
        Err(err) => {
            tracing::error!("a remote message can't be written: {err}");
            true
        }
    }
}
