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
    pub reject_rates: bool,
    pub refuse_once: bool,
    pub ignore_play: bool,
    pub basic: Vec<bool>,
    pub seek_ms: i64,
    pub stopped: usize,
    pub loads: Vec<i64>,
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
            while let Ok(request) = device.read().await {
                let now = context::ms(clock.clock().elapsed());
                position += (now - last) * speed;
                last = now;
                let mut response = None;
                let mut status = "HTTP/1.1 200 OK";
                if let Some(cmd) = notice(&request.body) {
                    match cmd.get("type").and_then(Value::as_string) {
                        Some("insertPlayQueueItem") => {
                            let Some(item) = cmd.get("item").and_then(Value::as_dictionary) else { break };
                            let Some(start) = item.get("Start-Position").and_then(read_time) else { break };
                            if !item
                                .get("Content-Location")
                                .and_then(Value::as_string)
                                .is_some_and(|v| v.contains("/api/v1/streams/"))
                            {
                                break;
                            }
                            position = start * 1000;
                            screens.update(&id, |s| {
                                if !s.loads.is_empty() {
                                    ready_at = now + s.seek_ms;
                                }
                                s.loads.push(start);
                            });
                        }
                        Some("setRate") => {
                            let Some(rate) = cmd.get("rate").and_then(Value::as_real) else { break };
                            speed = (rate * 1000.).round() as i64;
                            screens.update(&id, |s| {
                                s.rates.push((now, speed as i32));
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
                if device.reply(status, &[], &[]).await.is_err() {
                    break;
                }
                if request.first.starts_with("TEARDOWN") {
                    screens.update(&id, |s| s.stopped += 1);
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
