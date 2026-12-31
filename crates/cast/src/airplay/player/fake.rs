//! In-memory receiver for API integration tests. Interpret the actual
//! AirPlay plists, with position driven only by the test's manual clock.

use super::*;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use tokio::io::DuplexStream;

#[derive(Clone, Default)]
pub struct Receivers(Arc<Mutex<HashMap<String, Screen>>>);

#[derive(Default, Clone)]
pub struct Screen {
    pub sleeping: bool,
    /// Report the requested rate and readiness but keep the same position.
    pub frozen: bool,
    pub reject_rates: bool,
    pub refuse_once: bool,
    pub ignore_play: bool,
    pub basic: Vec<bool>,
    pub seek_ms: i64,
    /// Holds the playhead after Play, resume, seek, entering a correction
    /// and returning to normal speed, respectively.
    pub delays: [i64; 5],
    /// The simulated screen, independent of the positions the server polls.
    pub motion: (i64, i64, i64),
    pub stopped: usize,
    pub loads: Vec<i64>,
    pub live_sequences: Vec<u64>,
    pub rates: Vec<(i64, i32)>,
    pub positions: Vec<(i64, i64)>,
    pub shift: i64,
}

impl Receivers {
    pub fn update(&self, id: &str, f: impl FnOnce(&mut Screen)) {
        let mut screens = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        f(screens.entry(id.to_owned()).or_default());
    }
    pub fn screen(&self, id: &str) -> Screen {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned().unwrap_or_default()
    }

    pub(crate) fn open(&self, context: Context, device: &crate::Found, basic: bool) -> Session<DuplexStream> {
        self.update(&device.id, |s| s.basic.push(basic));
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (tell, notices) = mpsc::channel(8);
        let screens = self.clone();
        let id = device.id.clone();
        let clock = context.clone();
        tokio::spawn(async move {
            let mut device = Channel::over(theirs);
            let mut last = 0;
            let mut position = 0;
            let mut speed = 0;
            let mut ready_at = 0;
            let mut moving_at = 0;
            let mut inserted = false;
            let mut release = 0;
            while let Ok(request) = device.read().await {
                let now = context::ms(clock.clock().elapsed());
                screens.update(&id, |s| {
                    if !s.frozen {
                        position += (now - last.max(moving_at)).max(0) * speed;
                    }
                });
                last = now;
                let mut response = None;
                let mut status = "HTTP/1.1 200 OK";
                if let Some(cmd) = notice(&request.body) {
                    match cmd.get("type").and_then(Value::as_string) {
                        Some("insertPlayQueueItem") => {
                            let Some(item) = cmd.get("item").and_then(Value::as_dictionary) else { break };
                            let Some(start) = item.get("Start-Position").and_then(read_time) else { break };
                            if !item.get("Content-Location").and_then(Value::as_string).is_some_and(|v| {
                                v.contains("/api/v1/streams/")
                                    || (v.contains("/api/v1/live/streams/") && v.ends_with(".m3u8"))
                            }) {
                                break;
                            }
                            if let Some(location) = item.get("Content-Location").and_then(Value::as_string)
                                && location.contains("/api/v1/live/streams/")
                            {
                                let Some(seq) = location
                                    .rsplit('/')
                                    .next()
                                    .and_then(|part| part.strip_prefix('g'))
                                    .and_then(|file| file.split_once('-'))
                                    .and_then(|(seq, _)| seq.parse().ok())
                                else {
                                    break;
                                };
                                screens.update(&id, |s| s.live_sequences.push(seq));
                            }
                            position = start * 1000;
                            release = if inserted { 2 } else { 0 };
                            inserted = true;
                            screens.update(&id, |s| {
                                if !s.loads.is_empty() {
                                    ready_at = now + s.seek_ms;
                                }
                                s.loads.push(start);
                            });
                        }
                        Some("setRate") => {
                            let Some(rate) = cmd.get("rate").and_then(Value::as_real) else { break };
                            let old = speed;
                            speed = (rate * 1000.).round() as i64;
                            screens.update(&id, |s| {
                                s.rates.push((now, speed as i32));
                                if inserted && speed > 0 && speed != old {
                                    let kind = if old == 0 {
                                        release
                                    } else if speed == 1000 {
                                        4
                                    } else {
                                        3
                                    };
                                    moving_at = now + s.delays[kind];
                                    release = 1;
                                }
                                if s.ignore_play {
                                    speed = 0;
                                }
                                if s.reject_rates && speed != 1000 && speed != 0 {
                                    status = "HTTP/1.1 400 Bad Request";
                                }
                            });
                        }
                        Some("playbackInfo") => {
                            let Some(seq) = cmd.get("messageID") else { break };
                            screens.update(&id, |s| {
                                if std::mem::take(&mut s.refuse_once) {
                                    response = dict([("name", "itemFailedToPlay".into())]).into_dictionary();
                                    return;
                                }
                                position += std::mem::take(&mut s.shift) * 1000;
                                s.positions.push((now, position / 1000));
                                let info = dict([
                                    ("position", cm_time(position / 1000)),
                                    ("duration", cm_time(600_000)),
                                    ("rate", Value::Real(speed as f64 / 1000.)),
                                    ("readyToPlay", (!s.sleeping && now >= ready_at).into()),
                                ]);
                                response = dict([("messageID", seq.clone()), ("info", info)]).into_dictionary();
                            });
                        }
                        _ => {}
                    }
                }
                screens.update(&id, |s| s.motion = (now.max(moving_at), position, speed));
                // A canceled poll can leave an unread reply. The sender
                // may close before we answer, but the TV received Stop.
                if request.first.starts_with("TEARDOWN") {
                    screens.update(&id, |s| s.stopped += 1);
                    let _ = device.reply(status, &[], &[]).await;
                    break;
                }
                if device.reply(status, &[], &[]).await.is_err() {
                    break;
                }
                if response.is_some() && tell.send(response).await.is_err() {
                    break;
                }
            }
        });
        Session {
            control: Channel::over(ours),
            notices,
            session_id: "test".into(),
            stream_id: "1".into(),
            rtsp_url: "rtsp://test/1".into(),
            context,
            _tasks: vec![],
        }
    }
}

impl crate::Casting {
    pub fn simulate_receivers(&self, screens: Receivers) {
        let _ = self.inner.fake_receiver.set(screens);
    }
}

#[cfg(test)]
#[tokio::test]
async fn teardown_counts_even_if_the_sender_still_had_a_reply_to_read() {
    let screens = Receivers::default();
    let tv = crate::Found {
        id: "tv".into(),
        name: "Screen".into(),
        protocol: crate::Protocol::AirPlay,
        model: None,
        address: SocketAddr::from(([127, 0, 0, 1], 7000)),
        video: true,
    };
    let mut session = screens.open(Context::system(), &tv, false);
    // A stop cancels the poll after its request was written. The poll's
    // unread reply lets the sender finish teardown before the TV replies.
    assert!(futures_util::poll!(std::pin::pin!(session.command(info_request(1)))).is_pending());
    assert!(session.notices.recv().await.is_some());
    session.end().await;
    drop(session.control);
    assert!(session.notices.recv().await.is_none());
    assert_eq!(screens.screen("tv").stopped, 1);
}
