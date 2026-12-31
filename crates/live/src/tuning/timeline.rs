//! One output's media clock. A playlist is a sliding view of that clock.
//! A player's zero is the first segment of the first playlist of its load.

use super::*;

#[derive(Clone)]
pub struct Timeline {
    transcoder: Transcoder,
    output: String,
    pub height: Option<u32>,
    pub kbps: Option<u32>,
    window: Arc<Mutex<Window>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub first: u64,
    pub start_ms: i64,
    pub end_ms: i64,
}

impl Range {
    // Keep six seconds in hand for the live point. The clock
    // continues between playlist updates and while the next segment loads.
    pub fn live(self) -> i64 {
        (self.end_ms - 6000).max(self.start_ms)
    }

    /// At a moving boundary a seek to the very first sample could
    /// already be gone by the scheduled release.
    pub fn earliest(self) -> i64 {
        if self.start_ms == 0 { 0 } else { (self.start_ms + 3000).min(self.live()) }
    }
}

struct Window {
    first: u64,
    start_us: i64,
    durations: Vec<i64>,
    text: String,
    previous: Option<(u64, String)>,
}

impl Window {
    fn parse(text: String) -> Option<Self> {
        let mut first = None;
        let mut durations = Vec::new();
        let mut duration = None;
        for line in text.lines() {
            if let Some(n) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
                first = Some(n.parse::<u64>().ok()?);
            } else if let Some(d) = line.strip_prefix("#EXTINF:") {
                let seconds = d.split(',').next()?.parse::<f64>().ok()?;
                if !(0.001..=120.).contains(&seconds) {
                    return None;
                }
                duration = Some((seconds * 1_000_000.).round() as i64);
            } else if line.starts_with("#EXT-X-DISCONTINUITY") || line == "#EXT-X-ENDLIST" {
                return None;
            } else if !line.starts_with('#') && !line.is_empty() {
                let seq = first?.checked_add(durations.len() as u64)?;
                if line != format!("s{seq}.ts") {
                    return None;
                }
                durations.push(duration.take()?);
            }
        }
        if durations.is_empty() || duration.is_some() {
            return None;
        }
        Some(Self { first: first?, start_us: 0, durations, text, previous: None })
    }

    fn advance(&mut self, mut next: Self) -> Option<()> {
        let skipped = usize::try_from(next.first.checked_sub(self.first)?).ok()?;
        let overlap = self.durations.get(skipped..)?;
        if overlap.is_empty() || !next.durations.starts_with(overlap) {
            return None;
        }
        next.start_us = self.start_us.checked_add(self.durations[..skipped].iter().sum())?;
        // A load can cross a playlist refresh between its private plan
        // and its first GET. Only the immediately previous origin is safe.
        next.previous = if skipped == 0 {
            self.previous.take()
        } else if skipped == 1 {
            Some((self.first, std::mem::take(&mut self.text)))
        } else {
            None
        };
        *self = next;
        Some(())
    }

    fn range(&self) -> Range {
        Range {
            first: self.first,
            start_ms: (self.start_us + 500) / 1000,
            end_ms: (self.start_us + self.durations.iter().sum::<i64>() + 500) / 1000,
        }
    }
}

impl Timeline {
    pub fn range(&self) -> Range {
        self.window.lock().unwrap_or_else(PoisonError::into_inner).range()
    }

    pub async fn refresh(&self) -> Option<()> {
        // Retry short transport failures against this very same job.
        // A missing job, malformed playlist or lost overlap ends the clock.
        let text = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match self.transcoder.live_file(&self.output, "index.m3u8").await {
                    Ok(response) => {
                        if let Ok(text) = response.text().await {
                            return Some(text);
                        }
                    }
                    Err(
                        playback::TranscoderError::Unreachable(_)
                        | playback::TranscoderError::Refused { status: 500..=599, .. },
                    ) => {}
                    Err(_) => return None,
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .ok()??;
        if self.window.lock().unwrap_or_else(PoisonError::into_inner).text == text {
            return Some(());
        }
        let next = Window::parse(text)?;
        self.window.lock().unwrap_or_else(PoisonError::into_inner).advance(next)
    }
}

async fn playlist(transcoder: &Transcoder, output: &str) -> Option<String> {
    let response = transcoder.live_file(output, "index.m3u8").await.ok()?;
    response.text().await.ok()
}

pub(super) struct Bound {
    timeline: Timeline,
    loads: VecDeque<String>,
}

impl Session {
    pub(super) fn accepts_output(&self, output: &str) -> bool {
        self.bound.as_ref().is_none_or(|b| b.timeline.output == output)
    }
}

impl Tuning {
    /// The old viewers a successful start would replace. Only these ids
    /// can be left out of the count while both sets are still present.
    /// A browser and a TV with the same tuner id cannot replace one another.
    pub fn group_replacements(
        &self,
        profile: Uuid,
        devices: &[(Uuid, playback::ClientKind)],
        zap: u64,
    ) -> Option<Vec<Uuid>> {
        let state = self.0.state();
        let mut replaced = Vec::new();
        for s in state.sessions.values().filter(|s| s.viewer.profile == profile && s.zap < zap) {
            if let Some((_, kind)) = devices.iter().find(|(id, _)| *id == s.device) {
                if *kind != s.client.kind {
                    return None;
                }
                replaced.push(s.id);
            }
        }
        Some(replaced)
    }

    /// Recheck every reservation together before ending any older viewer.
    pub fn commit_group(
        &self,
        profile: Uuid,
        ids: &[Uuid],
        most: usize,
        replaced: &[Uuid],
        replace_titles: impl FnOnce() -> bool,
    ) -> bool {
        let count = self.0.plays.get().and_then(|plays| plays.counting());
        let _counting = count.as_ref().map(playback::StreamsCount::hold);
        {
            let state = self.0.state();
            let mut devices = std::collections::HashSet::new();
            for id in ids {
                let Some(s) = state.sessions.get(id).filter(|s| s.viewer.profile == profile && s.bound.is_some())
                else {
                    return false;
                };
                if !devices.insert(s.device)
                    || state.overtaken(profile, s.device, s.zap)
                    || state.sessions.values().any(|other| {
                        other.viewer.profile == profile
                            && other.device == s.device
                            && other.id != *id
                            && !replaced.contains(&other.id)
                    })
                {
                    return false;
                }
            }
            // All prepared viewers are in the count already. A TV's
            // tuner id must never discount an unrelated browser title.
            if ids.is_empty() || self.0.group_streams(&state, profile, replaced).len() > most || !replace_titles() {
                return false;
            }
        }
        self.0.end_where(|s| s.viewer.profile == profile && replaced.contains(&s.id), &EndReason::Replaced);
        true
    }

    /// Bind only after the actual output is known. Two renditions or a
    /// restarted job may use the same sequence numbers for different media.
    pub async fn bind_timeline(
        &self,
        watching: &Watching,
        existing: Option<&Timeline>,
        conversion: bool,
        plays: &Plays,
    ) -> Option<Timeline> {
        let (transcoder, output) = self.hls(&watching.key).await.ok()?;
        let timeline = match existing {
            Some(t) if t.output == output => t.clone(),
            Some(_) => return None,
            None => {
                let mut first = Window::parse(playlist(&transcoder, &output).await?)?;
                tokio::time::timeout(Duration::from_secs(12), async {
                    while first.range().end_ms - first.range().start_ms < 6000 {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        self.check(&watching.key).ok()?;
                        first.advance(Window::parse(playlist(&transcoder, &output).await?)?)?;
                    }
                    Some(())
                })
                .await
                .ok()??;
                Timeline {
                    output: output.clone(),
                    transcoder: transcoder.clone(),
                    height: plays.max_height,
                    kbps: plays.max_kbps,
                    window: Arc::new(Mutex::new(first)),
                }
            }
        };
        if !conversion {
            let plan = transcoder.live_status(&output).await.ok()?.plan?;
            if !watching.h264_aac
                || !matches!(plan.video.as_str(), "copy" | "none")
                || !matches!(plan.audio.as_str(), "copy" | "none")
            {
                return None;
            }
        }
        let mut state = self.0.state();
        let session = state.sessions.get_mut(&watching.session)?;
        session.bound = Some(Bound { timeline: timeline.clone(), loads: VecDeque::new() });
        Some(timeline)
    }

    /// A group key authorizes only its bound output.
    pub fn group_stream(&self, key: &str) -> bool {
        self.0.state().sessions.values().any(|s| s.bound.is_some() && same_key(&s.key, key))
    }

    /// A fresh item must actually start at the advertised origin. Once
    /// loaded it follows the sliding window without resetting its zero.
    pub fn group_playlist(&self, key: &str, name: &str, head: bool) -> Option<String> {
        let (seq, _) = name.strip_prefix('g')?.strip_suffix(".m3u8")?.split_once('-')?;
        let now = self.0.now();
        let mut state = self.0.state();
        let session = state.sessions.values_mut().find(|s| same_key(&s.key, key))?;
        let bound = session.bound.as_mut()?;
        let window = bound.timeline.window.lock().unwrap_or_else(PoisonError::into_inner);
        let text = if bound.loads.iter().any(|load| load == name) {
            &window.text
        } else {
            let seq = seq.parse::<u64>().ok()?;
            let first =
                if seq == window.first { &window.text } else { &window.previous.as_ref().filter(|p| p.0 == seq)?.1 };
            if head {
                return Some(String::new());
            }
            if bound.loads.len() == 8 {
                bound.loads.pop_front();
            }
            bound.loads.push_back(name.to_owned());
            first
        };
        if head {
            return Some(String::new());
        }
        session.last_seen = now;
        session.last_read = now;
        Some(text.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(first: u64, times: &[f64]) -> String {
        let mut text = format!("#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:{first}\n");
        for (i, d) in times.iter().enumerate() {
            text.push_str(&format!("#EXTINF:{d},\ns{}.ts\n", first + i as u64));
        }
        text
    }

    #[test]
    fn sliding_origins_share_one_clock_and_keep_fractional_durations() {
        let mut w = Window::parse(window(40, &[1.9996, 1.9996, 2.1])).unwrap();
        w.advance(Window::parse(window(41, &[1.9996, 2.1, 2.0])).unwrap()).unwrap();
        w.advance(Window::parse(window(42, &[2.1, 2., 1.])).unwrap()).unwrap();
        assert_eq!(w.range(), Range { first: 42, start_ms: 3999, end_ms: 9099 });
        for (first, seconds) in [(41, 2.1), (42, 2.2), (45, 2.0)] {
            assert!(w.advance(Window::parse(window(first, &[seconds, 2., 1.])).unwrap()).is_none());
        }
        assert!(Window::parse(window(43, &[2.]) + "#EXT-X-DISCONTINUITY\n").is_none());
    }

    #[tokio::test]
    async fn a_temporary_failure_retries_the_same_job_but_a_missing_job_ends_the_timeline() {
        use axum::{Json, Router, http::StatusCode, routing::get};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let polls = Arc::new(AtomicUsize::new(0));
        let counter = polls.clone();
        let app = Router::new()
            .route(
                "/v1/info",
                get(|| async {
                    Json(transcoder_api::TranscoderInfo {
                        name: "bosh-transcoder".into(),
                        version: env!("CARGO_PKG_VERSION").into(),
                        api_version: transcoder_api::API_VERSION,
                        ..Default::default()
                    })
                }),
            )
            .route(
                "/v1/live/test/index.m3u8",
                get(move || {
                    std::future::ready(match counter.fetch_add(1, Ordering::SeqCst) {
                        0 => (StatusCode::SERVICE_UNAVAILABLE, String::new()),
                        1 => (StatusCode::OK, window(41, &[2., 2., 2.])),
                        _ => (StatusCode::NOT_FOUND, String::new()),
                    })
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let timeline = Timeline {
            transcoder: Transcoder::connect(base.parse().unwrap(), "synthetic-token-long-enough").await.unwrap(),
            output: "test".into(),
            height: None,
            kbps: None,
            window: Arc::new(Mutex::new(Window::parse(window(40, &[2., 2., 2.])).unwrap())),
        };
        assert_eq!(timeline.refresh().await, Some(()));
        assert_eq!(timeline.range().start_ms, 2000);
        assert_eq!(timeline.refresh().await, None);
        assert_eq!(polls.load(Ordering::SeqCst), 3);
        server.abort();
    }
}
