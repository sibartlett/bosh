// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/cast/player.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: on the standard library's mutex, with `answers`,
// which checks a device added by address is a Cast one.
//! Playing on a Google Cast device: Google's Default Media Receiver started
//! on it, a stream loaded into it, what it plays followed, and the remote's
//! commands passed on. The device fetches the stream itself, from the
//! session's keyed address.

use std::net::SocketAddr;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::connection::{Connection, Incoming, NS_CONNECTION, NS_MEDIA, NS_RECEIVER, PLATFORM};
use crate::player::{Ended, Event, Failure, Media, State};

/// Google's own player, which every Cast device has: it plays HLS and MP4
/// from an address, with WebVTT subtitles beside.
pub const DEFAULT_MEDIA_RECEIVER: &str = "CC1AD845";

/// How long the device may take to start the player, and the player to
/// start the stream (a transcode's first segment comes first).
const LAUNCH_WITHIN: Duration = Duration::from_secs(20);
const LOAD_WITHIN: Duration = Duration::from_secs(60);
/// How long closing the player after a cast that failed may take, from
/// connecting to the stop.
const CLOSE_WITHIN: Duration = Duration::from_secs(10);

/// Google's player playing a stream on a device.
pub struct Player {
    connection: Connection,
    transport: String,
    /// The player app's session, which a device's own list of apps names.
    app_session: String,
    media_session: i64,
}

/// How far a cast got with Google's player on its device, for [`close`] to
/// close it should the cast not play.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Launched {
    /// It didn't ask for the player.
    #[default]
    No,
    /// It asked for the player and loaded nothing into it yet. It may be
    /// opening still, or be one that runs already, which the launch joins.
    Asked,
    /// Its stream was sent to this session of the player.
    Loaded(String),
    /// An AirPlay session of the cast's own, which ends with it: there's no
    /// player to close.
    Own,
}

impl Launched {
    /// Whether its stream reached the device, which may have ended what
    /// played there.
    pub fn sent(&self) -> bool {
        matches!(self, Self::Loaded(_) | Self::Own)
    }
}

impl Player {
    /// Starts Google's player on the device at the other end of
    /// `connection` and loads `media` into it. Its events come on the
    /// receiver returned, until it ends ([`Event::Ended`], then nothing).
    /// `launched` says how far it got.
    pub async fn start(
        connection: Connection,
        mut incoming: mpsc::Receiver<Incoming>,
        media: &Media,
        launched: &Mutex<Launched>,
    ) -> Result<(Player, mpsc::Receiver<Event>), Failure> {
        let got = |to: Launched| std::mem::replace(&mut *launched.lock().unwrap_or_else(PoisonError::into_inner), to);
        if !connection.open(PLATFORM).await {
            return Err(Failure::Lost);
        }
        // As an earlier try of the cast's may have left it.
        let before = got(Launched::Asked);
        let launch = connection
            .request(PLATFORM, NS_RECEIVER, json!({"type": "LAUNCH", "appId": DEFAULT_MEDIA_RECEIVER}))
            .await
            .ok_or(Failure::Lost)?;
        let (transport, app_session) = tokio::time::timeout(LAUNCH_WITHIN, async {
            loop {
                let message = incoming.recv().await.ok_or(Failure::Lost)?;
                if message.namespace != NS_RECEIVER {
                    continue;
                }
                let p = &message.payload;
                match p["type"].as_str() {
                    // The answer to this LAUNCH: an earlier status may name
                    // the player a cast before this one is closing.
                    Some("RECEIVER_STATUS") if p["requestId"] == launch => {
                        if let Some(app) = running(p) {
                            return Ok(app);
                        }
                    }
                    Some("LAUNCH_ERROR" | "INVALID_REQUEST") if p["requestId"] == launch => {
                        got(before);
                        return Err(Failure::NotStarted(reason(p)));
                    }
                    _ => {}
                }
            }
        })
        .await
        .map_err(|_| Failure::NotStarted("the device didn't start the player".into()))??;

        if !connection.open(&transport).await {
            return Err(Failure::Lost);
        }
        let load = connection.request(&transport, NS_MEDIA, load_request(media)).await.ok_or(Failure::Lost)?;
        // Only now is the player this cast's: launching one that runs
        // already joins it, and what it played goes on until the load.
        got(Launched::Loaded(app_session.clone()));
        // The stream's media session is the one the answer to the LOAD
        // names: the player may still be telling of another, such as the
        // stream a cast this one replaced left playing.
        let media_session = tokio::time::timeout(LOAD_WITHIN, async {
            let mut ours = None;
            loop {
                let message = incoming.recv().await.ok_or(Failure::Lost)?;
                let p = &message.payload;
                if message.namespace == NS_RECEIVER && p["type"] == "RECEIVER_STATUS" && running(p).is_none() {
                    return Err(Failure::NotStarted("the player was closed".into()));
                }
                if message.namespace != NS_MEDIA {
                    continue;
                }
                match p["type"].as_str() {
                    Some("MEDIA_STATUS") => {
                        for s in statuses(p) {
                            let Some(id) = s["mediaSessionId"].as_i64() else { continue };
                            if p["requestId"] == load {
                                ours = Some(id);
                            }
                            if ours != Some(id) {
                                continue;
                            }
                            if s["playerState"] != "IDLE" {
                                return Ok(id);
                            }
                            if s["idleReason"] == "ERROR" {
                                return Err(Failure::Refused("the player couldn't play it".into()));
                            }
                        }
                    }
                    Some("LOAD_FAILED" | "LOAD_CANCELLED" | "INVALID_REQUEST" | "ERROR") if p["requestId"] == load => {
                        return Err(Failure::Refused(reason(p)));
                    }
                    _ => {}
                }
            }
        })
        .await
        .map_err(|_| Failure::NotStarted("the player didn't start the stream".into()))??;

        let (events, received) = mpsc::channel(32);
        tokio::spawn(follow(incoming, events, app_session.clone(), media_session));
        let player = Player { connection, transport, app_session, media_session };
        Ok((player, received))
    }

    async fn media(&self, payload: Value) -> bool {
        let mut payload = payload;
        payload["mediaSessionId"] = json!(self.media_session);
        self.connection.request(&self.transport, NS_MEDIA, payload).await.is_some()
    }

    /// Asks where it is: the answer comes as an [`Event::Status`]. The
    /// player says so itself only when its state changes.
    pub async fn status(&self) -> bool {
        self.media(json!({"type": "GET_STATUS"})).await
    }

    pub async fn play(&self) -> bool {
        self.media(json!({"type": "PLAY"})).await
    }

    pub async fn pause(&self) -> bool {
        self.media(json!({"type": "PAUSE"})).await
    }

    pub async fn seek(&self, position_ms: i64) -> bool {
        self.media(json!({"type": "SEEK", "currentTime": position_ms as f64 / 1000.0})).await
    }

    /// Asks the device its volume: the answer comes as an
    /// [`Event::Volume`], as it does whenever the volume changes.
    pub async fn ask_volume(&self) -> bool {
        self.connection.request(PLATFORM, NS_RECEIVER, json!({"type": "GET_STATUS"})).await.is_some()
    }

    /// The device's own volume, 0 to 100. A level above 0 unmutes it too,
    /// as the slider shows a muted device at 0: a request sets either the
    /// level or the mute, not both.
    pub async fn set_volume(&self, percent: u8) -> bool {
        let level = f64::from(percent.min(100)) / 100.0;
        let set = |volume: Value| {
            self.connection.request(PLATFORM, NS_RECEIVER, json!({"type": "SET_VOLUME", "volume": volume}))
        };
        set(json!({"level": level})).await.is_some() && (percent == 0 || set(json!({"muted": false})).await.is_some())
    }

    /// Stops the stream alone: Google's player stays open, for a newer cast
    /// that may share it. A stream loaded since in its place plays on.
    pub async fn stop_stream(&self) {
        self.media(json!({"type": "STOP"})).await;
    }

    /// The session of Google's player it plays in.
    pub fn app_session(&self) -> &str {
        &self.app_session
    }

    /// Stops the stream and closes Google's player, which leaves the
    /// device as it was before the cast; then the connection ends.
    pub async fn stop(&self) {
        self.media(json!({"type": "STOP"})).await;
        self.connection.request(PLATFORM, NS_RECEIVER, json!({"type": "STOP", "sessionId": self.app_session})).await;
        self.connection.close();
    }

    /// Lets the device be, playing or not: the connection ends.
    pub fn leave(&self) {
        self.connection.close();
    }
}

/// How long a device added by address has to say what it runs.
const ANSWER_WITHIN: Duration = Duration::from_secs(3);

/// Whether a Google Cast device answers at `address`: it tells what it
/// runs when asked, as only a Cast device does. Asked of a device an
/// administrator adds by address.
pub async fn answers(address: SocketAddr) -> bool {
    let Ok((connection, mut incoming)) = Connection::connect(address).await else { return false };
    if !connection.open(PLATFORM).await {
        return false;
    }
    let Some(asked) = connection.request(PLATFORM, NS_RECEIVER, json!({"type": "GET_STATUS"})).await else {
        return false;
    };
    let answered = tokio::time::timeout(ANSWER_WITHIN, async {
        while let Some(message) = incoming.recv().await {
            let p = &message.payload;
            if message.namespace == NS_RECEIVER && p["type"] == "RECEIVER_STATUS" && p["requestId"] == asked {
                return true;
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    connection.close();
    answered
}

/// Closes Google's player on the device at `address`, which a cast opened
/// before it failed to play or was given up: it stays open and idle on the
/// TV otherwise. The one the cast's stream was sent to is closed while the
/// device still runs that session, within [`CLOSE_WITHIN`]. One only asked
/// for is waited for as it opens ([`LAUNCH_WITHIN`]), and closed only if
/// nothing plays in it, as the launch may have joined another's. So is one
/// loaded where an older cast of Bosh's played (`beside`): the device says
/// whether that one plays on, or was dropped for the stream that then didn't
/// play, which it may be loading still. Only while `still` holds as the stop
/// goes: a newer cast may join the same session meanwhile.
pub async fn close(address: SocketAddr, launched: &Launched, beside: bool, still: impl Fn() -> bool) {
    let (loaded, within) = match launched {
        Launched::No | Launched::Own => return,
        Launched::Asked => (None, LAUNCH_WITHIN + CLOSE_WITHIN),
        Launched::Loaded(session) => (Some(session), CLOSE_WITHIN),
    };
    let closing = async {
        let (connection, mut incoming) = Connection::connect(address).await.ok()?;
        if !connection.open(PLATFORM).await {
            return None;
        }
        connection.request(PLATFORM, NS_RECEIVER, json!({"type": "GET_STATUS"})).await?;
        // The player it runs, said again as that changes: the first may be
        // one still closing. And what it was asked, to say what it plays.
        let mut player: Option<(String, String)> = None;
        let mut asked = 0;
        let session = loop {
            let message = incoming.recv().await?;
            let p = &message.payload;
            if message.namespace == NS_RECEIVER && p["type"] == "RECEIVER_STATUS" {
                let runs = running(p);
                if let Some(loaded) = loaded {
                    let ours = runs.clone().filter(|(_, session)| session == loaded)?;
                    if !beside {
                        break ours.1;
                    }
                }
                if runs == player {
                    continue;
                }
                player = runs;
                if let Some((transport, _)) = &player {
                    if !connection.open(transport).await {
                        return None;
                    }
                    asked = connection.request(transport, NS_MEDIA, json!({"type": "GET_STATUS"})).await?;
                }
            } else if let Some((_, session)) = &player
                && message.namespace == NS_MEDIA
                && p["requestId"] == asked
            {
                // While it loads, its state is idle with another beside it.
                let idle = |s: &Value| s["playerState"] == "IDLE" && (beside || s["extendedStatus"].is_null());
                if p["type"] != "MEDIA_STATUS" || !statuses(p).all(idle) {
                    return None;
                }
                break session.clone();
            }
        };
        if still() {
            connection.request(PLATFORM, NS_RECEIVER, json!({"type": "STOP", "sessionId": session})).await;
        }
        connection.close();
        Some(())
    };
    let _ = tokio::time::timeout(within, closing).await;
}

/// The LOAD request for `media`.
fn load_request(media: &Media) -> Value {
    let mut info = json!({
        "contentId": media.url,
        "contentUrl": media.url,
        "contentType": media.content_type,
        "streamType": if media.live { "LIVE" } else { "BUFFERED" },
        "metadata": {"metadataType": 0, "title": media.title},
    });
    if media.fmp4 {
        info["hlsSegmentFormat"] = json!("fmp4");
        info["hlsVideoSegmentFormat"] = json!("fmp4");
    }
    let mut active = Vec::new();
    if let Some(subtitle) = &media.subtitle {
        info["tracks"] = json!([{
            "trackId": 1,
            "type": "TEXT",
            "subtype": "SUBTITLES",
            "trackContentId": subtitle.url,
            "trackContentType": "text/vtt",
            "name": subtitle.name,
            "language": subtitle.language,
        }]);
        active.push(1);
    }
    let mut load = json!({
        "type": "LOAD",
        "media": info,
        "autoplay": true,
        "activeTrackIds": active,
    });
    // A live stream starts at its live edge, which no time names.
    if !media.live {
        load["currentTime"] = json!(media.start_ms.max(0) as f64 / 1000.0);
    }
    load
}

/// Google's player, running on the device of a receiver status: its
/// transport (the address its messages go to) and app session.
fn running(status: &Value) -> Option<(String, String)> {
    let apps = status["status"]["applications"].as_array()?;
    let app = apps.iter().find(|a| a["appId"] == DEFAULT_MEDIA_RECEIVER)?;
    Some((app["transportId"].as_str()?.to_owned(), app["sessionId"].as_str()?.to_owned()))
}

/// The media statuses of a MEDIA_STATUS message.
fn statuses(payload: &Value) -> impl Iterator<Item = &Value> {
    payload["status"].as_array().into_iter().flatten()
}

/// What an error message says went wrong, for logs.
fn reason(payload: &Value) -> String {
    let words = payload["reason"].as_str().or(payload["detailedErrorCode"].as_str()).or(payload["type"].as_str());
    words.unwrap_or("unknown").chars().take(80).collect()
}

/// Turns what the device says into [`Event`]s until playing ends.
async fn follow(mut incoming: mpsc::Receiver<Incoming>, events: mpsc::Sender<Event>, app: String, media: i64) {
    let ended = loop {
        let Some(message) = incoming.recv().await else { break Ended::Lost };
        let p = &message.payload;
        match (message.namespace.as_str(), p["type"].as_str()) {
            (NS_RECEIVER, Some("RECEIVER_STATUS")) => {
                let apps = p["status"]["applications"].as_array().into_iter().flatten();
                let ours = apps.clone().any(|a| a["sessionId"] == app.as_str());
                if !ours {
                    // Another app in its place, or none: closed on the device.
                    let other = apps.into_iter().any(|a| a["isIdleScreen"] != true);
                    break if other { Ended::TakenOver } else { Ended::Stopped };
                }
                if let Some(level) = p["status"]["volume"]["level"].as_f64() {
                    let muted = p["status"]["volume"]["muted"] == true;
                    let percent = if muted { 0 } else { (level.clamp(0.0, 1.0) * 100.0).round() as u8 };
                    if events.send(Event::Volume(percent)).await.is_err() {
                        return;
                    }
                }
            }
            (NS_CONNECTION, Some("CLOSE")) => break Ended::Stopped,
            (NS_MEDIA, Some("MEDIA_STATUS")) => {
                for s in statuses(p).filter(|s| s["mediaSessionId"] == media) {
                    let position_ms = (s["currentTime"].as_f64().unwrap_or(0.0) * 1000.0) as i64;
                    let state = match s["playerState"].as_str() {
                        Some("PLAYING") => State::Playing,
                        Some("PAUSED") => State::Paused,
                        Some("BUFFERING" | "LOADING") => State::Buffering,
                        Some("IDLE") => {
                            let ended = match s["idleReason"].as_str() {
                                Some("FINISHED") => Ended::Finished,
                                Some("ERROR") => Ended::Failed,
                                // Another stream loaded in its place.
                                Some("INTERRUPTED") => Ended::TakenOver,
                                _ => Ended::Stopped,
                            };
                            let _ = events.send(Event::Ended(ended)).await;
                            return;
                        }
                        _ => continue,
                    };
                    if events.send(Event::Status { state, position_ms }).await.is_err() {
                        return;
                    }
                }
            }
            _ => {}
        }
    };
    let _ = events.send(Event::Ended(ended)).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Subtitle;

    #[test]
    fn a_load_names_the_stream_where_it_starts_and_its_subtitles() {
        let media = Media {
            url: "http://192.168.1.2:2674/api/v1/streams/k/master.m3u8".into(),
            content_type: "application/x-mpegurl".into(),
            start_ms: 600_500,
            title: "1917".into(),
            subtitle: Some(Subtitle {
                url: "http://192.168.1.2:2674/api/v1/streams/k/subtitles.vtt".into(),
                language: Some("eng".into()),
                name: "English".into(),
            }),
            fmp4: false,
            live: false,
        };
        let load = load_request(&media);
        assert_eq!(load["media"]["contentId"], media.url);
        assert_eq!(load["media"]["streamType"], "BUFFERED");
        assert_eq!(load["currentTime"], 600.5);
        assert_eq!(load["media"]["tracks"][0]["trackContentId"], media.subtitle.as_ref().unwrap().url);
        assert_eq!(load["activeTrackIds"], json!([1]));
        assert!(load["media"].get("hlsSegmentFormat").is_none());
        let plain = load_request(&Media { subtitle: None, fmp4: true, ..media });
        assert!(plain["media"].get("tracks").is_none());
        assert_eq!(plain["activeTrackIds"], json!([]));
        assert_eq!(
            (plain["media"]["hlsSegmentFormat"].clone(), plain["media"]["hlsVideoSegmentFormat"].clone()),
            (json!("fmp4"), json!("fmp4"))
        );
    }

    use super::super::frame::{self, Message};
    use tokio::io::DuplexStream;

    /// A Cast device at the other end of an in-memory stream: what Bosh
    /// sends comes out of `next`, and `say` answers.
    struct Device {
        stream: DuplexStream,
    }

    impl Device {
        /// The next message Bosh sent, heartbeats aside.
        async fn next(&mut self) -> Message {
            loop {
                let message = frame::read(&mut self.stream).await.unwrap().unwrap();
                if !message.namespace.ends_with("heartbeat") {
                    return message;
                }
            }
        }

        async fn say(&mut self, source: &str, namespace: &str, payload: Value) {
            let message = Message {
                source: source.into(),
                destination: "sender-bosh".into(),
                namespace: namespace.into(),
                payload: payload.to_string(),
            };
            frame::write(&mut self.stream, &message).await.unwrap();
        }

        fn status(apps: Value) -> Value {
            json!({"type": "RECEIVER_STATUS", "requestId": 0, "status": {"applications": apps}})
        }

        /// Answers the connection and the launch: Google's player runs.
        async fn launched(&mut self) {
            self.next().await;
            let launch: Value = serde_json::from_str(&self.next().await.payload).unwrap();
            let app = json!([{"appId": DEFAULT_MEDIA_RECEIVER, "transportId": "web-5", "sessionId": "s-1"}]);
            let mut answer = Device::status(app);
            answer["requestId"] = launch["requestId"].clone();
            self.say(PLATFORM, NS_RECEIVER, answer).await;
        }

        /// Answers a launch and a load as a Chromecast does, then is
        /// playing at 10 s.
        async fn starts_playing(&mut self) -> Value {
            assert_eq!(self.next().await.payload, r#"{"type":"CONNECT"}"#);
            let launch: Value = serde_json::from_str(&self.next().await.payload).unwrap();
            assert_eq!(launch["appId"], DEFAULT_MEDIA_RECEIVER);
            // The player of a cast before this one, closing, then the
            // answer to the launch.
            let closing = json!([{"appId": DEFAULT_MEDIA_RECEIVER, "transportId": "web-4", "sessionId": "s-0"}]);
            self.say(PLATFORM, NS_RECEIVER, Device::status(closing)).await;
            let app = json!([{"appId": DEFAULT_MEDIA_RECEIVER, "transportId": "web-5", "sessionId": "s-1"}]);
            let mut answer = Device::status(app);
            answer["requestId"] = launch["requestId"].clone();
            self.say(PLATFORM, NS_RECEIVER, answer).await;
            let connect = self.next().await;
            assert_eq!((connect.destination.as_str(), connect.payload.as_str()), ("web-5", r#"{"type":"CONNECT"}"#));
            let load = self.next().await;
            assert_eq!(load.destination, "web-5");
            let load: Value = serde_json::from_str(&load.payload).unwrap();
            self.say(
                "web-5",
                NS_MEDIA,
                json!({"type": "MEDIA_STATUS", "requestId": load["requestId"], "status": [
                    {"mediaSessionId": 7, "playerState": "BUFFERING", "currentTime": 10.0}
                ]}),
            )
            .await;
            load
        }
    }

    fn media() -> Media {
        Media {
            url: "http://bosh/api/v1/streams/k/master.m3u8".into(),
            content_type: "application/x-mpegurl".into(),
            start_ms: 10_000,
            title: "Heat".into(),
            subtitle: None,
            fmp4: false,
            live: false,
        }
    }

    #[test]
    fn a_live_channel_loads_at_its_live_edge() {
        let load = load_request(&Media { live: true, start_ms: 0, ..media() });
        assert_eq!(load["media"]["streamType"], "LIVE");
        assert!(load.get("currentTime").is_none());
        assert_eq!(load_request(&media())["media"]["streamType"], "BUFFERED");
    }

    fn pair() -> (Connection, mpsc::Receiver<Incoming>, Device) {
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (connection, incoming) = Connection::over(ours);
        (connection, incoming, Device { stream: theirs })
    }

    #[tokio::test]
    async fn a_cast_starts_plays_takes_commands_and_finishes() {
        let m = media();
        let (connection, incoming, mut device) = pair();
        let launched = Mutex::default();
        let (started, load) = tokio::join!(Player::start(connection, incoming, &m, &launched), device.starts_playing());
        assert_eq!(load["media"]["contentId"], media().url);
        let (player, mut events) = started.unwrap();

        device
            .say(
                "web-5",
                NS_MEDIA,
                json!({"type": "MEDIA_STATUS", "requestId": 0, "status": [
                    {"mediaSessionId": 7, "playerState": "PLAYING", "currentTime": 12.5}
                ]}),
            )
            .await;
        assert_eq!(events.recv().await, Some(Event::Status { state: State::Playing, position_ms: 12_500 }));

        assert!(player.seek(60_000).await);
        let seek: Value = serde_json::from_str(&device.next().await.payload).unwrap();
        assert_eq!(
            (seek["type"].as_str(), seek["currentTime"].as_f64(), seek["mediaSessionId"].as_i64()),
            (Some("SEEK"), Some(60.0), Some(7))
        );
        assert!(player.pause().await);
        assert!(device.next().await.payload.contains(r#""type":"PAUSE""#));
        assert!(player.set_volume(40).await);
        let volume = device.next().await;
        assert_eq!(volume.destination, PLATFORM);
        assert!(volume.payload.contains(r#""level":0.4"#));
        assert!(device.next().await.payload.contains(r#""volume":{"muted":false}"#), "unmuted");

        device
            .say(
                "web-5",
                NS_MEDIA,
                json!({"type": "MEDIA_STATUS", "requestId": 0, "status": [
                    {"mediaSessionId": 7, "playerState": "IDLE", "idleReason": "FINISHED", "currentTime": 0.0}
                ]}),
            )
            .await;
        assert_eq!(events.recv().await, Some(Event::Ended(Ended::Finished)));
        assert_eq!(events.recv().await, None);
    }

    #[tokio::test]
    async fn stopping_closes_the_player_on_the_device() {
        let m = media();
        let (connection, incoming, mut device) = pair();
        let launched = Mutex::default();
        let (started, _) = tokio::join!(Player::start(connection, incoming, &m, &launched), device.starts_playing());
        let (player, _events) = started.unwrap();
        player.stop().await;
        assert!(device.next().await.payload.contains(r#""type":"STOP""#));
        let close = device.next().await;
        assert_eq!(close.destination, PLATFORM);
        assert!(close.payload.contains(r#""sessionId":"s-1""#));
    }

    #[tokio::test]
    async fn another_app_taking_the_device_ends_the_cast() {
        let m = media();
        let (connection, incoming, mut device) = pair();
        let launched = Mutex::default();
        let (started, _) = tokio::join!(Player::start(connection, incoming, &m, &launched), device.starts_playing());
        let (_player, mut events) = started.unwrap();
        let youtube = json!([{"appId": "233637DE", "transportId": "web-9", "sessionId": "s-2"}]);
        device.say(PLATFORM, NS_RECEIVER, Device::status(youtube)).await;
        assert_eq!(events.recv().await, Some(Event::Ended(Ended::TakenOver)));
        // Closed on the device, back to its home screen.
        let (connection, incoming, mut device) = pair();
        let launched = Mutex::default();
        let (started, _) = tokio::join!(Player::start(connection, incoming, &m, &launched), device.starts_playing());
        let (_player, mut events) = started.unwrap();
        let home = json!([{"appId": "E8C28D3C", "transportId": "web-1", "sessionId": "b", "isIdleScreen": true}]);
        device.say(PLATFORM, NS_RECEIVER, Device::status(home)).await;
        assert_eq!(events.recv().await, Some(Event::Ended(Ended::Stopped)));
    }

    #[tokio::test]
    async fn the_start_waits_for_the_answer_to_its_own_load() {
        let m = media();
        let (connection, incoming, mut device) = pair();
        let answer = async {
            device.launched().await;
            device.next().await;
            let load: Value = serde_json::from_str(&device.next().await.payload).unwrap();
            // The stream a cast before this one left, ending as it is replaced.
            device
                .say(
                    "web-5",
                    NS_MEDIA,
                    json!({"type": "MEDIA_STATUS", "requestId": 0, "status": [
                        {"mediaSessionId": 3, "playerState": "IDLE", "idleReason": "ERROR"}
                    ]}),
                )
                .await;
            device
                .say(
                    "web-5",
                    NS_MEDIA,
                    json!({"type": "MEDIA_STATUS", "requestId": load["requestId"], "status": [
                        {"mediaSessionId": 8, "playerState": "IDLE"}
                    ]}),
                )
                .await;
            device
                .say(
                    "web-5",
                    NS_MEDIA,
                    json!({"type": "MEDIA_STATUS", "requestId": 0, "status": [
                        {"mediaSessionId": 8, "playerState": "BUFFERING", "currentTime": 10.0}
                    ]}),
                )
                .await;
        };
        let launched = Mutex::default();
        let (started, ()) = tokio::join!(Player::start(connection, incoming, &m, &launched), answer);
        assert_eq!(started.unwrap().0.media_session, 8);
    }

    #[tokio::test]
    async fn a_refused_load_or_a_vanished_device_fails_the_start() {
        let m = media();
        let (connection, incoming, mut device) = pair();
        let refuse = async {
            device.launched().await;
            device.next().await;
            let load: Value = serde_json::from_str(&device.next().await.payload).unwrap();
            device.say("web-5", NS_MEDIA, json!({"type": "LOAD_FAILED", "requestId": load["requestId"]})).await;
        };
        let launched = Mutex::default();
        let (started, ()) = tokio::join!(Player::start(connection, incoming, &m, &launched), refuse);
        assert!(matches!(started, Err(Failure::Refused(_))));
        assert_eq!(*launched.lock().unwrap(), Launched::Loaded("s-1".into()), "the player it loaded into, to close");

        let (connection, incoming, device) = pair();
        drop(device);
        let launched = Mutex::default();
        assert!(matches!(Player::start(connection, incoming, &m, &launched).await, Err(Failure::Lost)));
        assert!(!matches!(*launched.lock().unwrap(), Launched::Loaded(_)), "no player of its own");
    }

    #[test]
    fn the_player_is_found_among_the_devices_apps() {
        let status = json!({"type": "RECEIVER_STATUS", "status": {"applications": [
            {"appId": "E8C28D3C", "transportId": "web-1", "sessionId": "b", "isIdleScreen": true},
            {"appId": DEFAULT_MEDIA_RECEIVER, "transportId": "web-2", "sessionId": "a"},
        ]}});
        assert_eq!(running(&status), Some(("web-2".into(), "a".into())));
        assert_eq!(running(&json!({"status": {}})), None);
    }
}
