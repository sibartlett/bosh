//! `/socket`, Jellyfin's WebSocket (jellyfin.md#sessions-and-remote-control):
//! an app is told of changes to the libraries its profile may see
//! (`LibraryChanged`) and to its profile's watch state (`UserDataChanged`),
//! sent the commands for it as a target (`Playstate`, `GeneralCommand`,
//! `Play`), and, when it asks (`SessionsStart`), the sessions its profile
//! sees (`Sessions`).
//!
//! As Jellyfin keeps it: messages are JSON, `{"MessageType", "MessageId",
//! "Data"}`, sent as text and read as text or binary (Swiftfin sends
//! binary). The server says `ForceKeepAlive` (60 seconds) as it opens,
//! answers every `KeepAlive` with one (Swiftfin waits 10 seconds for an
//! answer), says `ForceKeepAlive` again to a socket silent for 45 seconds,
//! and closes one silent for 60.
//!
//! The sign-in is checked every [`SESSION_CHECKED_EVERY`], and at once
//! when the accounts say a Jellyfin token was deleted: the socket closes
//! with [`CLOSE_SIGNED_OUT`] when it ended, and the app is no target from
//! then; when the app signed in again, its sign-in going on by a new token,
//! whose socket keeps it one; or when it couldn't be checked for [`UNCHECKED_AT_MOST`], as the
//! server's own events stream does. The check doesn't count as using the sign-in, so an app left open
//! doesn't keep it from ending when idle.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Weak};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, Uri, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

use crate::client::{field, query_value};
use crate::erased::get;
use crate::ids::hex;
use crate::sessions::{Listing, OUTBOX, session_list, socket_message};
use crate::{Client, Jellyfin, JfError};

/// The most works one `LibraryChanged` lists.
const CHANGED_AT_MOST: u32 = 500;
/// The most changes a socket keeps of those it told of as they came since
/// it opened or last caught up: those it drops are told again if it falls
/// behind.
const TOLD_KEPT: usize = 1024;
/// How often a socket checks its sign-in still holds.
pub const SESSION_CHECKED_EVERY: Duration = Duration::from_secs(30);
/// How long a sign-in that can't be checked (the database is busy or
/// failing) is taken as holding.
pub const UNCHECKED_AT_MOST: Duration = Duration::from_secs(5 * 60);
/// The close code for a sign-in that ended.
pub const CLOSE_SIGNED_OUT: u16 = 4401;
/// The close code for a client that stopped saying anything.
const CLOSE_NO_ANSWER: u16 = 4408;
/// The close code when the server stops.
const CLOSE_GOING_AWAY: u16 = 1001;
/// The close code for a client that keeps sending past its pace.
const CLOSE_POLICY: u16 = 1008;
/// The keep-alive apps are told to keep, in seconds: Jellyfin's.
const KEEP_ALIVE_S: u64 = 60;
/// Silent this long, a socket is reminded (`ForceKeepAlive`), and silent
/// this long it's closed: Jellyfin's.
const REMIND_AFTER: Duration = Duration::from_secs(45);
const LOST_AFTER: Duration = Duration::from_secs(KEEP_ALIVE_S);
/// How often silence is looked for, at most.
const SILENCE_CHECKED_EVERY: Duration = Duration::from_secs(5);
/// The biggest message an app may send: they send keep-alives and feed
/// requests.
const MESSAGE_AT_MOST: usize = 16 * 1024;
/// Messages an app may send in a burst, and a second after; and messages
/// refused for that before the socket is closed.
const BURST: f64 = 20.0;
const PER_SECOND: f64 = 5.0;
const REFUSED_AT_MOST: u32 = 100;
/// The shortest and longest a `SessionsStart` feed may ask between lists.
const FEED_AT_LEAST: Duration = Duration::from_secs(1);
const FEED_AT_MOST: Duration = Duration::from_secs(60);

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new().route("/socket", get(socket))
}

/// `GET /socket?ApiKey=…&deviceId=…` (or the token in the `Authorization`
/// header), upgraded to the WebSocket.
async fn socket(
    State(jellyfin): State<Jellyfin>,
    headers: HeaderMap,
    uri: Uri,
    upgrade: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let client = Client::of(&headers);
    let raw = client.token.clone().or_else(|| query_value(uri.query(), &["api_key", "apikey"]));
    let Some(raw) = raw else { return JfError::Unauthorized.into_response() };
    // Told from before the token's checked: a sign-in ending meanwhile
    // isn't missed.
    let ended = jellyfin.inner.accounts.sign_ins_ended();
    let token = match jellyfin.inner.accounts.jellyfin_token(&raw).await {
        Ok(Some(token)) => token,
        Ok(None) => return JfError::Unauthorized.into_response(),
        Err(err) => return JfError::from(err).into_response(),
    };
    let limits = match jellyfin.limits_of(&token).await {
        Ok(limits) => limits,
        Err(err) => return err.into_response(),
    };
    let Ok(upgrade) = upgrade else { return JfError::BadRequest("jellyfin.notAWebSocket").into_response() };
    let accept_language = headers.get(header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok());
    let language = jellyfin.language(accept_language).await;
    let socket = Socket {
        jellyfin,
        raw: raw.into(),
        token,
        limits,
        client,
        language,
        ended,
        unchecked: None,
        feed: None,
        pace: Pace { tokens: BURST, at: Duration::ZERO, refused: 0 },
        told: HashMap::new(),
        opened: i64::MAX,
        data_since: None,
        data_told: BTreeSet::new(),
        caught_up: None,
        data_owed: false,
        libraries_owed: false,
    };
    upgrade.max_message_size(MESSAGE_AT_MOST).on_upgrade(move |ws| socket.run(ws))
}

/// A weak reference lets a remote check the exact sign-in without
/// keeping the socket's credential alive after it closes.
pub(crate) struct Connection {
    pub(crate) outbox: crate::sessions::Outbox,
    pub(crate) raw: Weak<str>,
}

/// One app's socket.
struct Socket {
    jellyfin: Jellyfin,
    /// Its token, to check again.
    raw: Arc<str>,
    token: accounts::TokenViewer,
    limits: limits::Effective,
    client: Client,
    language: &'static str,
    /// Told when sign-ins may have ended.
    ended: tokio::sync::watch::Receiver<()>,
    /// Since when its sign-in couldn't be checked, on the server's clock.
    unchecked: Option<Duration>,
    /// The sessions feed it asked for.
    feed: Option<Feed>,
    pace: Pace,
    /// The catalog's change number where each library's changes were last
    /// told, and where they're counted from for a library not told of yet:
    /// as the socket opened.
    told: HashMap<Uuid, i64>,
    opened: i64,
    /// The profile's change number for its data (catalog.md#changes) when
    /// the socket opened or last caught up: what a socket that fell behind
    /// is told from.
    data_since: Option<i64>,
    /// The changes told as they came since then, each a number and the
    /// work it changed (one number may change several works: an episode
    /// played and its show back on Continue Watching), at most
    /// [`TOLD_KEPT`]: a work whose latest change is among them isn't told
    /// again when the socket falls behind.
    data_told: BTreeSet<(i64, Uuid)>,
    /// The profile's change number its last catching up read to: changes
    /// still waiting at or below it were told by it.
    caught_up: Option<i64>,
    /// Telling or catching up on watch state, or on libraries, failed:
    /// caught up at the next check rather than the next time it falls
    /// behind.
    data_owed: bool,
    libraries_owed: bool,
}

/// A `SessionsStart` feed: the sessions, every so often, when they changed.
struct Feed {
    every: tokio::time::Interval,
    last: Option<String>,
}

/// How fast an app may send: a bucket of [`BURST`] refilled at
/// [`PER_SECOND`], and the messages refused for it.
struct Pace {
    tokens: f64,
    /// On the server's clock.
    at: Duration,
    refused: u32,
}

impl Pace {
    /// Whether a message may come now.
    fn allows(&mut self, now: Duration) -> bool {
        let since = now.saturating_sub(self.at).as_secs_f64();
        self.at = now;
        self.tokens = (self.tokens + since * PER_SECOND).min(BURST);
        // Refusals are forgiven with time, as tokens come back.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a count of seconds' worth, small")]
        let forgiven = (since * PER_SECOND) as u32;
        self.refused = self.refused.saturating_sub(forgiven);
        if self.tokens < 1.0 {
            self.refused += 1;
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// What a socket does next.
enum Next {
    Carry,
    Say(String),
    /// Several messages, in turn.
    SayEach(Vec<String>),
    Close(u16, &'static str),
    /// The app closed it: the close is answered.
    Closed,
}

impl Next {
    /// What it says, if it says anything.
    fn texts(self) -> Vec<String> {
        match self {
            Self::Say(text) => vec![text],
            Self::SayEach(texts) => texts,
            Self::Carry | Self::Close(..) | Self::Closed => Vec::new(),
        }
    }
}

/// What a silent socket is due: nothing, a reminder, or closing.
#[derive(Debug, PartialEq, Eq)]
enum Silence {
    Fine,
    Remind,
    Lost,
}

/// What a socket silent for `silent`, reminded or not since it last heard
/// anything, is due.
fn silence(silent: Duration, reminded: bool) -> Silence {
    if silent >= LOST_AFTER {
        Silence::Lost
    } else if silent >= REMIND_AFTER && !reminded {
        Silence::Remind
    } else {
        Silence::Fine
    }
}

/// The period a `SessionsStart`'s `"due,period"` asks for, in
/// milliseconds, within bounds.
fn feed_period(data: Option<&Value>) -> Duration {
    let text = data.and_then(Value::as_str).unwrap_or_default();
    let period = text.split(',').nth(1).and_then(|p| p.trim().parse::<u64>().ok()).unwrap_or(1000);
    Duration::from_millis(period).clamp(FEED_AT_LEAST, FEED_AT_MOST)
}

/// Takes the app's socket off the list when the socket's loop ends,
/// however it ends.
struct Opened {
    jellyfin: Jellyfin,
    token: Uuid,
    number: u64,
    /// Its device's record stays while it's open.
    _device: Option<playback::downloads::OpenDevice>,
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.jellyfin.socket_closed(self.token, self.number);
    }
}

impl Socket {
    /// The server's clock.
    fn now(&self) -> Duration {
        self.jellyfin.inner.context.clock().elapsed()
    }

    fn check_every(&self) -> Duration {
        self.jellyfin.inner.session_check.get().copied().unwrap_or(SESSION_CHECKED_EVERY)
    }

    async fn run(mut self, mut ws: WebSocket) {
        let (outbox, mut inbox) = mpsc::channel(OUTBOX);
        let connection = Connection { outbox, raw: Arc::downgrade(&self.raw) };
        let number = self.jellyfin.socket_opened(&self.token, &self.client, connection);
        let device = self.jellyfin.app_device_open(&self.token);
        let opened = Opened { jellyfin: self.jellyfin.clone(), token: self.token.id, number, _device: device };
        let mut people = self.jellyfin.inner.catalog.people_changes();
        let mut libraries = self.jellyfin.inner.library_changes.subscribe();
        let mut stopping = self.jellyfin.inner.stopping.subscribe();
        // Beside the socket, which a busy database mustn't hold up: it may
        // be listed by its own name for a moment.
        let (jellyfin, token) = (self.jellyfin.clone(), self.token.clone());
        tokio::spawn(async move {
            jellyfin.app_device_named(&token).await;
            jellyfin.app_device_connected(&token).await;
        });
        let mut check = tokio::time::interval(self.check_every());
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        check.reset();
        let mut alive = tokio::time::interval(SILENCE_CHECKED_EVERY.min(self.check_every()));
        alive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        alive.reset();
        let (mut heard, mut reminded) = (self.now(), false);
        self.pace.at = heard;
        if let Some(now) = self.mark().await {
            self.opened = now;
        }
        self.data_since = self.data_mark().await;

        let hello = socket_message(&self.jellyfin.inner, "ForceKeepAlive", Some(KEEP_ALIVE_S.into()));
        if !say(&mut ws, hello).await {
            return;
        }
        loop {
            let next = tokio::select! {
                message = ws.recv() => match message {
                    Some(Ok(message)) => {
                        (heard, reminded) = (self.now(), false);
                        match message {
                            Message::Text(text) => self.message(text.as_bytes()),
                            Message::Binary(bytes) => self.message(&bytes),
                            Message::Close(_) => Next::Closed,
                            Message::Ping(_) | Message::Pong(_) => Next::Carry,
                        }
                    }
                    None | Some(Err(_)) => return,
                },
                Some(message) = inbox.recv() => Next::Say(message),
                change = people.recv() => match change {
                    Ok(change) if change.profile == self.token.profile => {
                        let told = change.works().map(|(_, seq)| seq).max();
                        if told <= self.caught_up {
                            // Told already, by catching up after falling
                            // behind: it was written before that read.
                            Next::Carry
                        } else {
                            let next = self.user_data(change.works().map(|(work, _)| work).collect()).await;
                            if next.is_some() {
                                self.data_told(change.works());
                            } else {
                                // Read again with what was missed, at the next check.
                                self.data_owed = true;
                            }
                            next.unwrap_or(Next::Carry)
                        }
                    }
                    Ok(_) => Next::Carry,
                    // Changes missed in a burst: those since it was last
                    // told, read again.
                    Err(broadcast::error::RecvError::Lagged(_)) => self.data_missed().await,
                    Err(broadcast::error::RecvError::Closed) => return,
                },
                change = libraries.recv() => match change {
                    Ok((library, only_changed)) => self.library_changed(library, only_changed).await,
                    // Libraries' changes missed: each library it sees where
                    // something changed since it was last told of it is
                    // told what, and what's still waiting has nothing more
                    // to tell.
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        while libraries.try_recv().is_ok() {}
                        self.libraries_missed().await
                    }
                    Err(broadcast::error::RecvError::Closed) => return,
                },
                _ = check.tick() => match self.checked().await {
                    Next::Carry => self.catch_up_owed().await,
                    next => next,
                },
                Ok(()) = self.ended.changed() => self.checked().await,
                _ = alive.tick() => match silence(self.now().saturating_sub(heard), reminded) {
                    Silence::Fine => Next::Carry,
                    Silence::Remind => {
                        reminded = true;
                        Next::Say(socket_message(&self.jellyfin.inner, "ForceKeepAlive", Some(KEEP_ALIVE_S.into())))
                    }
                    Silence::Lost => Next::Close(CLOSE_NO_ANSWER, "No keep-alive."),
                },
                _ = async {
                    match &mut self.feed {
                        Some(feed) => feed.every.tick().await,
                        None => std::future::pending().await,
                    }
                } => self.sessions().await,
                () = async { let _ = stopping.wait_for(|&stop| stop).await; } => {
                    Next::Close(CLOSE_GOING_AWAY, "The server is stopping.")
                }
            };
            match next {
                Next::Carry => {}
                Next::Say(text) => {
                    if !say(&mut ws, text).await {
                        return;
                    }
                }
                Next::SayEach(texts) => {
                    for text in texts {
                        if !say(&mut ws, text).await {
                            return;
                        }
                    }
                }
                Next::Close(code, reason) => {
                    // Off the targets at once, whatever the app does now.
                    drop(opened);
                    drop(self);
                    let frame = CloseFrame { code, reason: Utf8Bytes::from_static(reason) };
                    let sent = tokio::time::timeout(SEND_AT_MOST, ws.send(Message::Close(Some(frame)))).await;
                    if matches!(sent, Ok(Ok(()))) {
                        read_out(&mut ws).await;
                    }
                    return;
                }
                Next::Closed => {
                    drop(opened);
                    drop(self);
                    return read_out(&mut ws).await;
                }
            }
        }
    }

    /// A message from the app: `KeepAlive` is answered, a sessions feed
    /// started or stopped; anything else is let be, as Jellyfin does.
    fn message(&mut self, bytes: &[u8]) -> Next {
        if !self.pace.allows(self.now()) {
            if self.pace.refused >= REFUSED_AT_MOST {
                return Next::Close(CLOSE_POLICY, "Too many messages.");
            }
            return Next::Carry;
        }
        let Ok(value) = serde_json::from_slice::<Value>(bytes) else { return Next::Carry };
        let kind = field(&value, "MessageType").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "KeepAlive" => Next::Say(socket_message(&self.jellyfin.inner, "KeepAlive", None)),
            "SessionsStart" => {
                let mut every = tokio::time::interval(feed_period(field(&value, "Data")));
                every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                self.feed = Some(Feed { every, last: None });
                Next::Carry
            }
            "SessionsStop" => {
                self.feed = None;
                Next::Carry
            }
            _ => Next::Carry,
        }
    }

    /// The sessions, for the feed, when they changed since it was last
    /// sent them.
    async fn sessions(&mut self) -> Next {
        let list =
            match session_list(&self.jellyfin, &self.token, &self.limits.access, self.language, Listing::default())
                .await
            {
                Ok(list) => list,
                Err(_) => return Next::Carry,
            };
        let Ok(data) = serde_json::to_value(list) else { return Next::Carry };
        // Times change with every list: only the rest tells a change.
        let mut compared = data.clone();
        if let Some(sessions) = compared.as_array_mut() {
            for session in sessions.iter_mut().filter_map(Value::as_object_mut) {
                session.remove("LastActivityDate");
                session.remove("LastPlaybackCheckIn");
            }
        }
        let compared = compared.to_string();
        let Some(feed) = &mut self.feed else { return Next::Carry };
        if feed.last.as_deref() == Some(compared.as_str()) {
            return Next::Carry;
        }
        feed.last = Some(compared);
        Next::Say(socket_message(&self.jellyfin.inner, "Sessions", Some(data)))
    }

    /// One `UserDataChanged` for a change to the profile's data on
    /// `works` (one, or a season's or a show's episodes marked), those the
    /// profile may still see; none when they can't be read.
    async fn user_data(&self, works: Vec<Uuid>) -> Option<Next> {
        let catalog = &self.jellyfin.inner.catalog;
        let profile = self.token.profile;
        let read = async {
            // Those it sees, with their kinds, in one query.
            let seen = catalog.work_summaries(&self.limits.access, &works).await?;
            let mut list = Vec::with_capacity(seen.len());
            // A show or a season as an item of it carries, played by its
            // episodes (rare: a favorite or a rating); the rest cheaply, as
            // marking a show changes each of its episodes.
            let mut plain = Vec::with_capacity(seen.len());
            for work in works {
                let Some(summary) = seen.get(&work) else { continue };
                if matches!(summary.kind.as_str(), "show" | "season") {
                    let caller = crate::Caller {
                        token: self.token.clone(),
                        limits: self.limits.clone(),
                        app_device: self.jellyfin.app_device(&self.token),
                        // Read only: nothing plays.
                        path_home: None,
                        address: None,
                        receiver: false,
                    };
                    match crate::items::item_user_data(&self.jellyfin, &caller, work).await {
                        Ok(data) => list.push(data),
                        Err(JfError::NotFound) => {}
                        Err(err) => return Err(err),
                    }
                } else {
                    plain.push(work);
                }
            }
            let data = catalog.people_data(profile, &plain).await?;
            let durations = catalog.durations(&self.limits.access, &plain).await?;
            for work in plain {
                list.push(crate::items::user_data(&hex(work), data.get(&work), durations.get(&work).copied()));
            }
            Ok(list)
        };
        let read: Result<Vec<crate::items::UserData>, JfError> = read.await;
        match read {
            Ok(list) if list.is_empty() => Some(Next::Carry),
            Ok(list) => {
                let data = json!({ "UserId": hex(profile), "UserDataList": list });
                Some(Next::Say(socket_message(&self.jellyfin.inner, "UserDataChanged", Some(data))))
            }
            Err(JfError::NotFound) => Some(Next::Carry),
            Err(err) => {
                tracing::warn!("a change to watch state can't be told to a Jellyfin app: {err:?}");
                None
            }
        }
    }

    /// Notes the changes to `works` told as they came.
    fn data_told(&mut self, works: impl Iterator<Item = (Uuid, i64)>) {
        let Some(since) = self.data_since else { return };
        self.data_told.extend(works.filter(|(_, seq)| *seq > since).map(|(work, seq)| (seq, work)));
        // The oldest go first: at worst, told again.
        while self.data_told.len() > TOLD_KEPT {
            self.data_told.pop_first();
        }
    }

    /// The catalog's change number now; none when it can't be read.
    async fn mark(&self) -> Option<i64> {
        let read = self.jellyfin.inner.catalog.change_number().await;
        read.inspect_err(|err| tracing::warn!("the catalog's changes can't be counted for a Jellyfin app: {err}")).ok()
    }

    /// The profile's change number for its data now; none when it can't
    /// be read.
    async fn data_mark(&self) -> Option<i64> {
        let read = self.jellyfin.inner.catalog.profile_change_number(self.token.profile).await;
        read.inspect_err(|err| tracing::warn!("a profile's changes can't be counted for a Jellyfin app: {err}")).ok()
    }

    /// One `UserDataChanged` for the works whose data the profile changed
    /// since the socket opened or last caught up, but those whose latest
    /// change it was told of as it came, at most
    /// [`CHANGED_AT_MOST`], the latest: for a socket that missed some
    /// changes as they came.
    async fn data_missed(&mut self) -> Next {
        let Some(since) = self.data_since else {
            // Counted from now, for the next time.
            tracing::warn!("changes to watch state were missed by a Jellyfin app and can't be read again");
            self.data_owed = false;
            self.data_since = self.data_mark().await;
            self.caught_up = self.data_since;
            self.data_told.clear();
            return Next::Carry;
        };
        // Read before what changed, so a change meanwhile is told again
        // rather than missed.
        let now = self.data_mark().await;
        let catalog = &self.jellyfin.inner.catalog;
        let told: Vec<(Uuid, i64)> = self.data_told.iter().map(|(seq, work)| (*work, *seq)).collect();
        let works = match catalog.people_changed_since(self.token.profile, since, &told, CHANGED_AT_MOST).await {
            Ok(works) => works,
            Err(err) => {
                tracing::warn!("changes to watch state missed by a Jellyfin app can't be read again: {err}");
                self.data_owed = true;
                return Next::Carry;
            }
        };
        let next = if works.is_empty() { Some(Next::Carry) } else { self.user_data(works).await };
        // Counted from now only once told: what couldn't be is read again
        // at the next check, or the next time the socket falls behind.
        self.data_owed = next.is_none();
        if next.is_some() {
            if let Some(now) = now {
                // Each told was written, so numbered, before `now` was read.
                self.data_since = Some(now);
                self.data_told.clear();
            }
            self.caught_up = now;
        }
        next.unwrap_or(Next::Carry)
    }

    /// `LibraryChanged` for each library the profile sees that changed
    /// since it was last told of it, after missing some changes as they
    /// came: what changed in each.
    async fn libraries_missed(&mut self) -> Next {
        let seen = match self.jellyfin.inner.catalog.libraries_seen(&self.limits.access).await {
            Ok(seen) => seen,
            Err(err) => {
                tracing::warn!("libraries' changes missed by a Jellyfin app can't be told: {err}");
                self.libraries_owed = true;
                return Next::Carry;
            }
        };
        self.libraries_owed = false;
        let mut said = Vec::with_capacity(seen.len());
        for library in seen {
            said.extend(self.tell_library(library.id, true).await);
        }
        Next::SayEach(said)
    }

    /// `LibraryChanged` for `library`, where the profile may see it: the
    /// movies, shows, seasons and episodes it sees there that changed
    /// since it was last told of the library (or since it opened), new
    /// ones as added, at most [`CHANGED_AT_MOST`]. With none found, more
    /// than that, any that left it, one there its profile doesn't see
    /// changed (as an edit may have just hidden it), or a collection of it
    /// changed, the library itself is updated too, so apps read it again;
    /// with `only_changed`, nothing when nothing changed.
    async fn library_changed(&mut self, library: Uuid, only_changed: bool) -> Next {
        match self.jellyfin.inner.catalog.libraries_seen(&self.limits.access).await {
            Ok(seen) if seen.iter().any(|l| l.id == library) => {
                self.tell_library(library, only_changed).await.map_or(Next::Carry, Next::Say)
            }
            Ok(_) => Next::Carry,
            Err(err) => {
                tracing::warn!("a library's change can't be told to a Jellyfin app: {err}");
                // Told with what was missed, at the next check.
                self.libraries_owed = true;
                Next::Carry
            }
        }
    }

    /// [`Socket::library_changed`]'s message for a library the profile
    /// sees; with `only_changed`, none when nothing changed in it (a work
    /// left it, one its profile doesn't see changed, or a collection
    /// changed, counts) since it was last told of it.
    async fn tell_library(&mut self, library: Uuid, only_changed: bool) -> Option<String> {
        let catalog = &self.jellyfin.inner.catalog;
        let since = self.told.get(&library).copied().unwrap_or(self.opened);
        // Read before what changed, so a change meanwhile is told next time.
        let now = self.mark().await;
        // Unknown (no number to count from, or a failed read): told as
        // changed, so the app reads it again.
        let changes = if since == i64::MAX {
            None
        } else {
            let access = &self.limits.access;
            match catalog.library_changes(access, library, since, CHANGED_AT_MOST).await {
                Ok(changes) => Some(changes),
                Err(err) => {
                    tracing::warn!("what changed in a library can't be told to a Jellyfin app: {err}");
                    None
                }
            }
        };
        if let Some(now) = now {
            self.told.insert(library, now);
        }
        if only_changed && changes.as_ref().is_some_and(catalog::LibraryChanges::is_empty) {
            return None;
        }
        let changes = changes.unwrap_or_default();
        let id = hex(library);
        // More than are listed, or what isn't listed (some left it, one
        // not seen or a collection changed): the library too, so apps read it again.
        let added: Vec<String> = changes.added.iter().map(|w| hex(*w)).collect();
        let mut updated: Vec<String> = changes.updated.iter().map(|w| hex(*w)).collect();
        if changes.more || changes.unlisted || (added.is_empty() && updated.is_empty()) {
            updated.push(id.clone());
        }
        let folders: Vec<&str> = if added.is_empty() { Vec::new() } else { vec![id.as_str()] };
        let data = json!({
            "FoldersAddedTo": folders,
            "FoldersRemovedFrom": [],
            "ItemsAdded": added,
            "ItemsRemoved": [],
            "ItemsUpdated": updated,
            "CollectionFolders": [id],
            "IsEmpty": false,
        });
        Some(socket_message(&self.jellyfin.inner, "LibraryChanged", Some(data)))
    }

    /// Catching up again where it failed last time ([`Socket::data_owed`]).
    async fn catch_up_owed(&mut self) -> Next {
        let mut said = Vec::new();
        if self.libraries_owed {
            said.extend(self.libraries_missed().await.texts());
        }
        if self.data_owed {
            said.extend(self.data_missed().await.texts());
        }
        if said.is_empty() { Next::Carry } else { Next::SayEach(said) }
    }

    /// The check every [`SESSION_CHECKED_EVERY`]: the sign-in still holds,
    /// and what its profile may see is read again.
    async fn checked(&mut self) -> Next {
        let now = self.jellyfin.inner.context.clock().elapsed();
        match self.jellyfin.inner.accounts.jellyfin_token_checked(&self.raw).await {
            Ok(Some(token)) if token.id == self.token.id => {
                self.unchecked = None;
                match self.jellyfin.limits_of(&token).await {
                    Ok(limits) => self.limits = limits,
                    Err(_) => tracing::warn!("a Jellyfin app's limits can't be read again, so the last are kept"),
                }
                self.token = token;
                Next::Carry
            }
            Ok(_) => {
                // No target from now, whichever of its sockets sees it first;
                // unless its sign-in goes on by a new token, or can't be
                // read: closing takes this socket alone away.
                if matches!(self.jellyfin.inner.accounts.jellyfin_token_by_id(self.token.id).await, Ok(None)) {
                    self.jellyfin.forget_app(self.token.id);
                }
                Next::Close(CLOSE_SIGNED_OUT, "Signed out.")
            }
            Err(err) => {
                let since = *self.unchecked.get_or_insert(now);
                if now.saturating_sub(since) >= UNCHECKED_AT_MOST {
                    // Only this socket: another of the app's may yet be
                    // checked.
                    return Next::Close(CLOSE_SIGNED_OUT, "The sign-in can't be checked.");
                }
                tracing::warn!("a Jellyfin app's sign-in can't be checked now, so it's taken as holding: {err}");
                Next::Carry
            }
        }
    }
}

/// How long a send may wait on an app that doesn't read: past it, the
/// socket is given up rather than left to hold its loop.
const SEND_AT_MOST: Duration = Duration::from_secs(10);

/// How long a socket that closes is read on, dropping what comes, until its
/// connection ends. One the server closes waits so for the app's close in
/// answer: let go with the app's messages unread, the connection is reset,
/// and the app can lose the last messages and the close's code. One the app
/// closes is sent its answer so.
const CLOSE_ANSWERED_WITHIN: Duration = Duration::from_secs(1);

/// Reads `ws` on, dropping what comes, until its connection ends
/// ([`CLOSE_ANSWERED_WITHIN`] at most): reading sends the answer to a close
/// the app sent.
async fn read_out(ws: &mut WebSocket) {
    let read = async { while let Some(Ok(_)) = ws.recv().await {} };
    let _ = tokio::time::timeout(CLOSE_ANSWERED_WITHIN, read).await;
}

/// Sends `text`; false when the socket is gone or doesn't take it in time.
async fn say(ws: &mut WebSocket, text: String) -> bool {
    matches!(tokio::time::timeout(SEND_AT_MOST, ws.send(Message::Text(text.into()))).await, Ok(Ok(())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_socket_is_reminded_then_closed() {
        let s = Duration::from_secs;
        assert_eq!(silence(s(10), false), Silence::Fine);
        assert_eq!(silence(s(46), false), Silence::Remind);
        assert_eq!(silence(s(50), true), Silence::Fine, "once");
        assert_eq!(silence(s(60), true), Silence::Lost);
        assert_eq!(silence(s(61), false), Silence::Lost);
    }

    #[test]
    fn a_feed_asks_its_period_within_bounds() {
        assert_eq!(feed_period(Some(&json!("0,1500"))), Duration::from_millis(1500));
        assert_eq!(feed_period(Some(&json!("2000,2000"))), Duration::from_secs(2));
        assert_eq!(feed_period(Some(&json!("0,10"))), FEED_AT_LEAST);
        assert_eq!(feed_period(Some(&json!("0,99999999"))), FEED_AT_MOST);
        assert_eq!(feed_period(None), Duration::from_secs(1));
    }

    #[test]
    fn an_app_past_its_pace_is_refused() {
        let at = Duration::from_secs(100);
        let mut pace = Pace { tokens: BURST, at, refused: 0 };
        let allowed = (0..100).filter(|_| pace.allows(at)).count();
        assert_eq!(allowed as f64, BURST);
        assert_eq!(pace.refused, 80);
        assert!(pace.allows(at + Duration::from_secs(1)), "refilled with time");
    }
}
