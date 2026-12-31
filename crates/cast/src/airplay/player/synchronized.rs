//! Timed AirPlay video. A successful setRate says nothing about when a
//! receiver actually moves. Schedule the command on the server's clock,
//! then measure the movement on that same clock.

mod attachment;
use super::*;
use crate::synchronized::Timing;
use targets::{SyncMode, SyncPlan, SyncState};

const POLL: Duration = Duration::from_millis(180);
const MAX_ROUND_TRIP: i64 = 40;

#[derive(Clone, Copy)]
pub(crate) struct Sample {
    pub at: i64,
    pub position: i64,
    pub rate: i32,
    pub state: SyncState,
    pub delay: u32,
}

#[derive(Default, PartialEq)]
enum Start {
    #[default]
    Load,
    Resume,
    Seek,
    Retry,
}

#[derive(Default)]
struct Release {
    timing: Timing,
    kind: Start,
    sent: i64,
    frozen: i64,
    samples: Vec<i64>,
}

impl Release {
    fn delay(&self, now: i64) -> i64 {
        self.timing.with(|h| {
            let startup = h.startup.delay(now);
            match self.kind {
                Start::Load | Start::Retry => startup,
                Start::Seek => h.seek.delay(now).or(startup),
                // Releasing a held frame avoids loading an item. A previous
                // return to normal is a better cold estimate than a full load.
                Start::Resume => h.resume.delay(now).or_else(|| h.exit.delay(now)),
            }
            .unwrap_or(0)
        })
    }

    fn when(&self, plan: &SyncPlan) -> i64 {
        // A TV that froze a frame late must also be released later.
        plan.at_ms + (self.frozen - plan.position_ms).clamp(-250, 250) - self.delay(plan.at_ms)
    }

    fn observe(&mut self, at: i64, position: i64) {
        let advance = position - self.frozen;
        if advance <= 80 || self.samples.len() >= 3 {
            return;
        }
        self.samples.push(at - self.sent - advance);
        if self.samples.len() == 3 {
            self.samples.sort_unstable();
            let measured = self.samples[1];
            if self.samples[2] - self.samples[0] < 40 && (0..=500).contains(&measured) {
                self.timing.with(|h| match self.kind {
                    Start::Load => h.startup.record(at, measured),
                    Start::Resume => h.resume.record(at, measured),
                    Start::Seek => h.seek.record(at, measured),
                    Start::Retry => {}
                });
            }
        }
    }
}

/// Project the measured motion on both sides of setRate to the instant
/// the command was sent. A rate acknowledgement alone can't measure loss.
struct Switch {
    position: i64,
    samples: Vec<i64>,
}

pub(crate) struct Transport<S> {
    session: Session<S>,
    item: String,
    url: String,
    // Replacing the queue item loads a new sliding playlist. A window
    // update alone never changes the origin of an item already loaded.
    window: Option<(u64, i64)>,
    origin: i64,
    retired: std::collections::VecDeque<String>,
    requests: Requests,
    feedback: i64,
    release: Release,
    switch: Option<Switch>,
    position: i64,
    revision: Option<u64>,
    rate: i32,
    changed: i64,
    last: Option<(i64, i64)>,
    moving: u8,
    started: bool,
    ready: bool,
    sought: bool,
    last_good: i64,
    last_playing_position: i64,
    mismatch: Option<i64>,
    duration: Option<i64>,
    ended: bool,
    lead: i64,
    retries: u8,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> Transport<S> {
    pub fn new(session: Session<S>, media: Media) -> Self {
        Self::at(session, media.url, media.start_ms)
    }

    fn at(session: Session<S>, url: String, position: i64) -> Self {
        Self {
            item: uuid(&session.context),
            session,
            url,
            window: None,
            origin: 0,
            retired: Default::default(),
            requests: Requests::default(),
            feedback: 0,
            release: Release::default(),
            switch: None,
            position,
            revision: None,
            rate: 0,
            changed: 0,
            last: None,
            moving: 0,
            started: false,
            ready: false,
            sought: false,
            last_good: 0,
            last_playing_position: position,
            mismatch: None,
            duration: None,
            ended: false,
            lead: 0,
            retries: 0,
        }
    }

    pub fn use_timing(&mut self, timing: Timing, retry: bool) {
        self.release.timing = timing;
        if retry {
            self.release.kind = Start::Retry;
        }
    }

    fn now(&self) -> i64 {
        context::ms(self.session.context.clock().elapsed())
    }

    pub fn window(&mut self, live: &targets::LivePlan) {
        self.window = Some((live.first, live.origin_ms));
    }

    fn prepare_item(&mut self, position: i64) -> (String, i64) {
        if let Some((first, origin)) = self.window {
            self.origin = origin;
            let url = format!("{}g{first}-{}.m3u8", self.url, uuid(&self.session.context));
            // Zero can select the receiver's own live edge.
            (url, (position - origin).max(1))
        } else {
            (self.url.clone(), position.max(0))
        }
    }

    pub async fn load(&mut self) -> io::Result<()> {
        // Check fractional command support with an empty queue. Never
        // play a bit of the person's movie as a calibration signal.
        self.session.command(rate(0.995)).await?;
        self.session.command(rate(0.)).await?;
        let (url, start) = self.prepare_item(self.position);
        self.session.command(insert(&self.item, &url, Some(start))).await?;
        for command in properties(&self.item) {
            self.session.command(command).await?;
        }
        self.speed(0).await
    }

    async fn speed(&mut self, per_mille: i32) -> io::Result<()> {
        self.changed = self.now();
        self.switch = self
            .last
            .filter(|(at, _)| {
                self.moving >= 2
                    && self.rate != 0
                    && per_mille != 0
                    && self.rate != per_mille
                    && self.changed - at <= 250
            })
            .map(|(at, position)| Switch {
                position: position + (self.changed - at) * i64::from(self.rate) / 1000,
                samples: Vec::new(),
            });
        self.session.command(rate(f64::from(per_mille) / 1000.)).await?;
        self.rate = per_mille;
        self.mismatch = None;
        self.last = None;
        self.moving = 0;
        Ok(())
    }

    async fn seek(&mut self, position: i64, kind: Start) -> io::Result<()> {
        let (url, start) = self.prepare_item(position);
        let next = self.session.replace_item(&self.item, &url, start).await?;
        if self.retired.len() == 8 {
            self.retired.pop_front();
        }
        self.retired.push_back(std::mem::replace(&mut self.item, next));
        self.ready = false;
        self.position = position;
        self.release.kind = kind;
        self.sought = true;
        self.speed(0).await
    }

    // Only waiting between commands may be interrupted by a plan update.
    // Canceling a partially written request would corrupt the channel.
    pub async fn apply(&mut self, plan: &SyncPlan) -> io::Result<()> {
        if let Some(live) = &plan.live {
            self.window(live);
        }
        if self.revision == Some(plan.revision) {
            if plan.mode == SyncMode::Play && self.rate != 0 && self.rate != plan.rate_per_mille {
                self.speed(plan.rate_per_mille).await?;
            }
            return Ok(());
        }
        self.revision = Some(plan.revision);
        self.sought = false;
        self.ended = false;
        self.mismatch = None;
        self.lead = 0;
        self.retries = 0;
        if self.rate != 0 {
            self.speed(0).await?;
            self.release.kind = Start::Resume;
        }
        let held = self.ready && (self.position - plan.position_ms).abs() <= 250;
        // The first millisecond is our request for the live origin.
        // A revised plan can arrive before the second ready reading.
        let at_origin =
            self.window.is_some() && plan.position_ms == self.origin && self.position == self.origin.saturating_add(1);
        if !held && !at_origin && self.position != plan.position_ms {
            self.seek(plan.position_ms, Start::Seek).await?;
        }
        self.ready = held && plan.mode == SyncMode::Play;
        self.last = None;
        self.changed = self.now();
        self.last_good = self.changed;
        Ok(())
    }

    fn release_at(&self, plan: &SyncPlan) -> Option<i64> {
        (self.ready && self.rate == 0 && plan.mode == SyncMode::Play).then(|| self.release.when(plan) + self.lead)
    }

    pub fn wait(&self, plan: &SyncPlan) -> Duration {
        self.release_at(plan)
            .map_or(POLL, |at| Duration::from_millis((at - self.now()).max(0) as u64).min(FEEDBACK_EVERY))
    }

    pub async fn poll(&mut self, plan: &SyncPlan) -> io::Result<Option<Sample>> {
        let now = self.now();
        let release = self.release_at(plan);
        // Don't put another round trip in front of an imminent release.
        if release.is_some_and(|at| (1..=250).contains(&(at - now))) {
            return Ok(None);
        }
        if let Some(at) = release.filter(|at| now >= *at) {
            // A slow seek can miss the scheduled release entirely. Aim
            // the next seek ahead by the time this one took to load.
            if now - at > 500 {
                if self.retries >= 2 {
                    return Err(invalid("AirPlay missed its scheduled start"));
                }
                self.retries += 1;
                self.lead = now - plan.at_ms + (now - self.changed).max(500) + 100;
                self.seek(plan.position_ms.saturating_add(self.lead), Start::Retry).await?;
                return Ok(None);
            }
            self.release.samples.clear();
            self.speed(1000).await?;
            self.release.sent = self.changed;
            self.last_good = self.changed;
            self.started = false;
            return Ok(None);
        }
        if now - self.last_good > if self.rate == 0 { 30_000 } else { 15_000 } {
            return Err(invalid("AirPlay stopped reporting progress"));
        }
        if now - self.feedback >= context::ms(FEEDBACK_EVERY) {
            self.session.control.request("POST", "/feedback", true, &[], &[]).await?;
            self.feedback = now;
        }
        if self.ended {
            // The queue item is gone, but the session still belongs to
            // this TV until Next, a takeover or a disconnect.
            while let Ok(notice) = self.session.notices.try_recv() {
                let notice = notice.ok_or_else(|| invalid("event connection closed"))?;
                // A final playbackInfo response can follow the item
                // being cleared. Only unsolicited notices matter now.
                if self.requests.reply(&notice).is_some() || notice.contains_key("info") {
                    continue;
                }
                let told = read_notice(&notice);
                if told.failed
                    || told.item_changed.flatten().is_some_and(|id| id != self.item && !self.retired.contains(&id))
                {
                    return Err(invalid("AirPlay session was replaced"));
                }
            }
            if self.session.notices.is_closed() {
                return Err(invalid("event connection closed"));
            }
            return Ok(Some(self.end_sample(now)));
        }
        let start = self.now();
        self.session.command(self.requests.next(self.session.context.clock().elapsed())).await?;
        // A missing measurement can be abandoned without interrupting
        // a write or leaving an unread command response in the channel.
        let deadline = tokio::time::sleep(Duration::from_secs(1));
        tokio::pin!(deadline);
        loop {
            let notice = tokio::select! {
                () = &mut deadline => {
                    self.last = None;
                    self.moving = 0;
                    return Ok(None);
                }
                notice = self.session.notices.recv() => notice,
            };
            let notice = notice.flatten().ok_or_else(|| invalid("event connection closed"))?;
            let end = self.now();
            let answer = match self.requests.reply(&notice) {
                Some(false) => continue,
                Some(true) => true,
                None => false,
            };
            if answer {
                self.release.timing.with(|h| h.network.record(end, end - start));
            }
            if answer && end - start >= MAX_ROUND_TRIP {
                self.last = None;
                self.moving = 0;
                return Ok(None);
            }
            let mut told = read_notice(&notice);
            if self.window.is_some() {
                told.duration_ms = None;
                told.position_ms = told.position_ms.filter(|p| *p >= 0).and_then(|p| p.checked_add(self.origin));
            }
            if let Some(item) = &told.item_changed {
                if item.as_ref().is_some_and(|item| self.retired.contains(item)) {
                    continue;
                }
                if item.is_none() && self.at_end(self.position, end, plan) {
                    self.ended = true;
                    return Ok(Some(self.end_sample(end)));
                }
                if item.as_ref() != Some(&self.item) {
                    return Err(invalid("AirPlay item was replaced"));
                }
            }
            if told.failed {
                return Err(io::Error::new(io::ErrorKind::Unsupported, "AirPlay refused the stream"));
            }
            if !answer {
                continue;
            }
            let ready = told.ready.unwrap_or(told.duration_ms.is_some()) && told.state != Some(State::Buffering);
            if self.rate == 0
                && told.rate == Some(0.)
                && ready
                && !self.sought
                && told.position_ms.is_some_and(|p| p.abs_diff(plan.position_ms.saturating_add(self.lead)) > 250)
            {
                self.seek(plan.position_ms.saturating_add(self.lead), Start::Retry).await?;
                return Ok(None);
            }
            return self.measure(plan, told, ready, start + (end - start) / 2);
        }
    }

    fn at_end(&self, position: i64, at: i64, plan: &SyncPlan) -> bool {
        self.rate != 0 && at >= plan.at_ms && self.duration.is_some_and(|d| position >= d - AT_THE_END_MS)
    }

    fn end_sample(&mut self, at: i64) -> Sample {
        self.last_good = at;
        Sample { at, position: self.position, rate: 0, state: SyncState::Ended, delay: 0 }
    }

    fn measure(&mut self, plan: &SyncPlan, told: Told, ready: bool, at: i64) -> io::Result<Option<Sample>> {
        // A channel and its rolling origin can both be more than a day old.
        let limit = plan.live.as_ref().map_or(86_400_000, |live| live.edge_ms.saturating_add(6000));
        let position = told.position_ms.filter(|p| (0..=limit).contains(p));
        let rate = told.rate.filter(|r| r.is_finite() && (0.0..=2.).contains(r)).map(|r| (r * 1000.).round() as i32);
        self.duration = told.duration_ms.or(self.duration);
        if let Some(position) = position
            && rate == Some(0)
            && self.at_end(position, at, plan)
        {
            self.position = position;
            return Ok(Some(self.end_sample(at)));
        }
        let previous = self.last;
        let stalled = at - self.changed > 1500;
        // A live TV may report an empty buffer while the playhead
        // advances normally. Keep taking samples in that case. It still
        // takes two matching intervals below to establish playback.
        let matched = position.filter(|_| rate == Some(self.rate));
        let moving = previous.zip(matched).is_some_and(|((t, p), position)| {
            let dt = at - t;
            let advance = position - p;
            (45..=500).contains(&dt)
                && advance > 40
                && (advance - dt * i64::from(self.rate) / 1000).abs() <= 18.min(dt / 5)
        });
        // A noisy interval proves neither motion nor a stall. Allow
        // progress briefly after confirmed playback. Even if a slow
        // reply cleared last, position still holds the last reading.
        let sample_live = self.window.is_some()
            && told.ready == Some(true)
            && self.rate > 0
            && matched.is_some_and(|p| {
                if !self.started {
                    return previous.is_none() || moving;
                }
                if moving {
                    return true;
                }
                // After lost replies, compare the whole gap at unchanged
                // speed. This can restart sampling, never confirm playback.
                let elapsed = at - self.last_good;
                let on_time = self.changed <= self.last_good
                    && (p - self.last_playing_position).abs_diff(elapsed * i64::from(self.rate) / 1000)
                        <= MAX_ROUND_TRIP as u64;
                p > self.position && (elapsed <= 1500 || on_time)
            });
        let buffering = told.state == Some(State::Buffering) && !sample_live;
        let ready = ready || sample_live;
        let Some(position) = matched.filter(|_| !buffering && ready) else {
            if buffering {
                self.switch = None;
                self.release.samples.clear();
                if self.rate != 0 {
                    self.release.kind = Start::Retry;
                }
            }
            self.last = None;
            self.moving = 0;
            let was_ready = self.rate == 0 && std::mem::take(&mut self.ready);
            // A motionless start isn't a pause. Repeatedly holding the
            // group would reset this receiver's deadline on every try.
            let paused = self.started && rate == Some(0) && self.rate != 0;
            let loading = self.rate == 0 && rate == Some(0) && !ready;
            let starting = self.rate != 0 && !self.started && rate == Some(0) && position.is_some();
            if buffering || loading || starting {
                self.mismatch = None;
            } else if at - *self.mismatch.get_or_insert(at) > 1500 && !paused {
                return Err(invalid("AirPlay timing missing or requested rate ignored"));
            }
            // A pause on the receiver holds the clock like a stall. A
            // receiver can also lose readiness while waiting for a peer.
            if was_ready || (self.rate != 0 && self.started && stalled && (buffering || paused)) {
                return Ok(Some(Sample {
                    at,
                    position: self.position,
                    rate: rate.unwrap_or(0),
                    state: SyncState::Buffering,
                    delay: 0,
                }));
            }
            return Ok(None);
        };
        self.mismatch = None;
        let rate = self.rate;
        self.position = position;
        self.last = Some((at, position));
        if self.rate == 0 {
            if position.abs_diff(plan.position_ms.saturating_add(self.lead)) > 250 {
                if self.sought && stalled {
                    return Err(invalid("AirPlay seek was ignored"));
                }
                return Ok(None);
            }
            if previous.is_some_and(|(t, p)| at > t && p.abs_diff(position) <= 10) {
                self.ready = true;
                self.last_good = at;
                self.release.frozen = position - self.lead;
                if plan.mode != SyncMode::Play {
                    // Reserve time for slow polls without relaxing the 40 ms limit.
                    let delay = self.release.delay(at) + self.release.timing.with(|h| h.network.slowest(at)).min(1000);
                    return Ok(Some(Sample { at, position, rate, state: SyncState::Ready, delay: delay as u32 }));
                }
            }
            return Ok(None);
        }
        // An isolated jump to a seek target isn't evidence of playback.
        self.moving = if moving { self.moving.saturating_add(1) } else { 0 };
        if let Some(switch) = &mut self.switch {
            let elapsed = at - self.changed;
            // The first poll can still be inside the interruption.
            // Keep a rolling window until two moving intervals agree.
            if switch.samples.len() == 3 {
                switch.samples.remove(0);
            }
            switch.samples.push(switch.position + elapsed * i64::from(rate) / 1000 - position);
            if elapsed > 1500 {
                self.switch = None;
            } else if self.moving >= 2
                && let [a, b, c] = switch.samples[..]
            {
                let mut losses = [a, b, c];
                losses.sort_unstable();
                let loss = losses[1];
                if losses[2] - losses[0] <= 12 && (-5..=250).contains(&loss) {
                    self.release.timing.with(|h| {
                        let estimate = if rate == 1000 { &mut h.exit } else { &mut h.enter };
                        // Store elapsed time independent of fractional speed.
                        estimate.record(at, (loss.max(0) * 1000 + i64::from(rate) / 2) / i64::from(rate));
                    });
                    self.switch = None;
                }
            }
        }
        // Learn on the same readings that confirm motion, before
        // the first correction changes the speed.
        if rate == 1000 && self.changed == self.release.sent {
            self.release.observe(at, position - self.lead);
            if self.moving >= 2 && (1..3).contains(&self.release.samples.len()) {
                return Ok(None);
            }
        }
        if self.moving < 2 {
            if self.started && stalled && previous.is_some_and(|(t, p)| at > t && position == p) {
                return Ok(Some(Sample { at, position, rate, state: SyncState::Buffering, delay: 0 }));
            }
            return Ok(None);
        }
        if at < plan.at_ms {
            return Ok(None);
        }
        self.started = true;
        self.ready = true;
        self.last_good = at;
        self.last_playing_position = position;
        Ok(Some(Sample { at, position, rate, state: SyncState::Playing, delay: 0 }))
    }

    pub async fn close(&mut self) {
        self.session.end().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use targets::SyncStatus;
    use uuid::Uuid;

    fn media(start_ms: i64) -> Media {
        Media {
            url: String::new(),
            content_type: String::new(),
            start_ms,
            title: String::new(),
            subtitle: None,
            fmp4: false,
            live: false,
        }
    }

    fn plan() -> SyncPlan {
        SyncPlan {
            live: None,
            attached: None,
            release: false,
            session: Uuid::nil(),
            ticket: None,
            work: None,
            revision: 1,
            at_ms: 1000,
            position_ms: 90000,
            status: SyncStatus::Waiting,
            mode: SyncMode::Play,
            rate_per_mille: 1000,
        }
    }

    #[tokio::test]
    async fn only_a_live_start_at_the_origin_needs_a_positive_position() {
        let (session, _, _) = super::super::tests::session();
        let mut tv = Transport::new(session, media(0));
        assert_eq!(tv.prepare_item(0).1, 0);
        tv.window = Some((20, 40000));
        let (url, start) = tv.prepare_item(40000);
        assert!(url.contains("g20-"));
        assert_eq!(start, 1);
        assert_eq!(tv.origin, 40000);
        assert_eq!(tv.prepare_item(45300).1, 5300);

        tv.position = 40001;
        tv.apply(&SyncPlan { position_ms: 40000, ..plan() }).await.unwrap();
        assert!(!tv.sought);
    }

    fn empty_buffer(position: i64) -> Told {
        Told {
            state: Some(State::Buffering),
            ready: Some(true),
            position_ms: Some(position),
            rate: Some(1.),
            ..Told::default()
        }
    }

    #[tokio::test]
    async fn an_empty_live_buffer_needs_motion_to_keep_playing() {
        let (session, _, _) = super::super::tests::session();
        let mut tv = Transport::new(session, media(90000));
        tv.window = Some((0, 0));
        tv.rate = 1000;
        let plan = plan();
        for (at, pos) in [(2000, 90000), (2180, 90180)] {
            assert!(tv.measure(&plan, empty_buffer(pos), false, at).unwrap().is_none());
        }
        let reading = tv.measure(&plan, empty_buffer(90360), false, 2360).unwrap().unwrap();
        assert_eq!(reading.state, SyncState::Playing);
        let stopped = tv.measure(&plan, empty_buffer(90360), false, 2540).unwrap().unwrap();
        assert_eq!(stopped.state, SyncState::Buffering);

        let not_ready = Told { ready: Some(false), ..empty_buffer(90720) };
        assert_eq!(tv.measure(&plan, not_ready, false, 2720).unwrap().unwrap().state, SyncState::Buffering);
        tv.window = None;
        assert_eq!(tv.measure(&plan, empty_buffer(90900), false, 2900).unwrap().unwrap().state, SyncState::Buffering);
    }

    #[tokio::test]
    async fn a_noisy_live_interval_does_not_hold_the_group_but_sustained_slow_playback_does() {
        let (session, _, _) = super::super::tests::session();
        let mut tv = Transport::new(session, media(90360));
        tv.window = Some((0, 0));
        tv.rate = 1000;
        tv.started = true;
        tv.last = Some((2360, 90360));
        tv.last_good = 2360;
        let plan = plan();
        // A noisy advance is inconclusive. A creeping player cannot
        // keep extending the time since the last confirmed playback.
        for i in 1..=8 {
            assert!(tv.measure(&plan, empty_buffer(90360 + 155 * i), false, 2360 + 180 * i).unwrap().is_none());
        }
        let creeping = tv.measure(&plan, empty_buffer(91755), false, 3980).unwrap().unwrap();
        assert_eq!(creeping.state, SyncState::Buffering);
    }

    #[tokio::test]
    async fn live_progress_across_a_poll_gap_can_restart_sampling_but_not_confirm_playback() {
        let plan = plan();
        for advance in [0, 500, 2000] {
            let (session, _, _) = super::super::tests::session();
            let mut tv = Transport::new(session, media(90000));
            tv.window = Some((0, 0));
            tv.rate = 1000;
            for i in 0..=2 {
                let _ = tv.measure(&plan, empty_buffer(90000 + 180 * i), false, 2000 + 180 * i).unwrap();
            }
            assert!(tv.started);
            tv.last = None;
            tv.moving = 0;
            let sample = tv.measure(&plan, empty_buffer(90360 + advance), false, 4360).unwrap();
            if advance != 2000 {
                assert_eq!(sample.unwrap().state, SyncState::Buffering);
                continue;
            }
            assert!(sample.is_none());
            assert!(tv.measure(&plan, empty_buffer(92540), false, 4540).unwrap().is_none());
            let resumed = tv.measure(&plan, empty_buffer(92720), false, 4720).unwrap().unwrap();
            assert_eq!(resumed.state, SyncState::Playing);
        }
    }

    #[tokio::test]
    async fn a_slow_reply_cannot_hide_a_frozen_live_player() {
        let (mut session, tell, mut device) = super::super::tests::session();
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        session.context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(5)));
        let mut tv = Transport::new(session, media(90000));
        tv.window = Some((0, 0));
        tv.rate = 1000;
        tv.started = true;
        tv.last = Some((1820, 90000));
        tv.last_good = 1820;
        tv.feedback = 1820;
        clock.advance(Duration::from_secs(2));
        let server = async {
            for delay in [40, 0] {
                let _ = super::super::tests::next_command(&mut device).await;
                clock.advance(Duration::from_millis(delay));
                let mut reply = super::super::tests::info(90., 600., 1.);
                reply
                    .get_mut("info")
                    .unwrap()
                    .as_dictionary_mut()
                    .unwrap()
                    .insert("playbackBufferEmpty".into(), true.into());
                tell.send(Some(reply)).await.unwrap();
            }
        };
        let client = async {
            assert!(tv.poll(&plan()).await.unwrap().is_none());
            assert!(tv.last.is_none());
            clock.advance(POLL);
            assert_eq!(tv.poll(&plan()).await.unwrap().unwrap().state, SyncState::Buffering);
        };
        tokio::join!(server, client);
    }

    #[test]
    fn release_uses_three_consistent_readings_and_the_frozen_frame() {
        let mut timing = Release { sent: 500, frozen: 90020, ..Release::default() };
        assert_eq!(timing.when(&SyncPlan { at_ms: 2000, ..plan() }), 2020);
        for (at, position) in [(700, 90120), (900, 90321), (1100, 90520)] {
            timing.observe(at, position);
        }
        assert_eq!(timing.when(&SyncPlan { at_ms: 2000, ..plan() }), 1920);
        timing.kind = Start::Seek;
        timing.samples.clear();
        for (at, position) in [(700, 90120), (900, 90321), (1100, 90400)] {
            timing.observe(at, position);
        }
        assert_eq!(timing.timing.with(|h| h.seek.delay(1200)), None);
        timing.samples.clear();
        for (at, position) in [(700, 90160), (900, 90361), (1100, 90560)] {
            timing.observe(at, position);
        }
        assert_eq!(timing.when(&SyncPlan { at_ms: 2000, ..plan() }), 1960);
        timing.kind = Start::Resume;
        assert_eq!(timing.when(&SyncPlan { at_ms: 2000, ..plan() }), 2020);
    }

    #[tokio::test]
    async fn stale_replies_and_isolated_position_jumps_cannot_confirm_a_start() {
        let (mut session, tell, mut device) = super::super::tests::session();
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        session.context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(5)));
        let mut tv = Transport::new(session, media(0));
        tv.rate = 1000;
        tv.retired.push_back("old".into());
        let answer = |seq: u64, position: f64| {
            let mut msg = super::super::tests::info(position, 600., 1.);
            msg.insert("messageID".into(), Value::Integer(seq.into()));
            Some(msg)
        };
        let server = async {
            for seq in 1..=4 {
                let _ = super::super::tests::next_command(&mut device).await;
                if seq == 1 {
                    clock.advance(Duration::from_millis(40));
                }
                let mut stale = answer(seq - 1, 12.).unwrap();
                stale.insert("name".into(), "itemFailedToPlay".into());
                tell.send(Some(stale)).await.unwrap();
                tell.send(
                    dict([("name", "currentItemChanged".into()), ("itemCurrent", dict([("uuid", "old".into())]))])
                        .into_dictionary(),
                )
                .await
                .unwrap();
                tell.send(answer(seq, 90. + 0.18 * seq as f64)).await.unwrap();
            }
        };
        let client = async {
            let plan = plan();
            clock.advance(Duration::from_millis(1000));
            for _ in 0..3 {
                assert!(tv.poll(&plan).await.unwrap().is_none());
                clock.advance(POLL);
            }
            let reading = tv.poll(&plan).await.unwrap().unwrap();
            assert_eq!((reading.at, reading.position, reading.state), (1580, 90720, SyncState::Playing));
            tv.rate = 995;
            let ignored = read_notice(&super::super::tests::info(93., 600., 1.));
            assert!(tv.measure(&plan, ignored.clone(), true, 3000).unwrap().is_none());
            assert!(tv.measure(&plan, ignored, true, 4600).is_err());
        };
        tokio::join!(server, client);
    }

    #[tokio::test]
    async fn learns_both_switch_delays_only_from_sustained_motion() {
        let (session, _, _) = super::super::tests::session();
        let mut tv = Transport::new(session, media(90000));
        for (rate, changed, loss) in [(1050, 1000, 80), (1000, 2000, 65), (950, 3000, 150)] {
            tv.switch = Some(Switch { position: 90000, samples: vec![] });
            tv.rate = rate;
            tv.changed = changed;
            tv.last = None;
            tv.moving = 0;
            for dt in [200, 400, 600] {
                let jump = if rate == 950 && dt == 400 { 60 } else { 0 };
                let position = 90000 + (dt - loss) * i64::from(rate) / 1000 + jump;
                let told =
                    Told { position_ms: Some(position), rate: Some(f64::from(rate) / 1000.), ..Default::default() };
                tv.measure(&plan(), told, true, changed + dt).unwrap();
            }
        }
        tv.release.timing.with(|recent| {
            assert_eq!(recent.enter.delay(4000), Some(80));
            assert_eq!(recent.exit.delay(4000), Some(65));
        });
    }

    #[tokio::test]
    async fn a_retry_does_not_train_startup_and_a_long_switch_outlasts_the_first_poll() {
        let (session, _, _) = super::super::tests::session();
        let mut tv = Transport::new(session, media(90000));
        let timing = Timing::default();
        tv.use_timing(timing.clone(), true);
        tv.release.frozen = 90000;
        for dt in [200, 400, 600] {
            tv.release.observe(dt, 90000 + dt - 100);
        }
        assert_eq!(timing.with(|h| h.startup.delay(600)), None);
        tv.switch = Some(Switch { position: 90000, samples: vec![] });
        tv.rate = 1000;
        tv.changed = 1000;
        for dt in [180, 360, 540, 720] {
            let told = Told { position_ms: Some(90000 + (dt - 220_i64).max(0)), rate: Some(1.), ..Default::default() };
            tv.measure(&plan(), told, true, 1000 + dt).unwrap();
        }
        assert_eq!(timing.with(|h| h.exit.delay(1800)), Some(220));
    }

    #[tokio::test]
    async fn learns_a_long_delay_before_correcting_and_keeps_a_shorter_copy_until_next() {
        let (session, _, _) = super::super::tests::session();
        let mut tv = Transport::new(session, media(90000));
        let plan = plan();
        let buffering = Told { state: Some(State::Buffering), ..Default::default() };
        tv.ready = true;
        let held = tv.measure(&plan, buffering.clone(), false, 500).unwrap().unwrap();
        assert_eq!((held.state, held.position), (SyncState::Buffering, 90000));
        assert!(!tv.ready);
        let waiting = Told { rate: Some(0.), position_ms: Some(0), ..Default::default() };
        for at in [600, 2400] {
            assert!(tv.measure(&plan, waiting.clone(), false, at).unwrap().is_none());
        }
        tv.rate = 1000;
        tv.release.sent = 1000;
        tv.changed = 1000;
        tv.release.frozen = 90000;
        for n in 1..=4 {
            let at = 1000 + n * 180;
            let told = Told { position_ms: Some(90000 + n * 180 - 150), rate: Some(1.), ..Default::default() };
            let sample = tv.measure(&plan, told, true, at).unwrap();
            if n < 4 {
                assert!(sample.is_none());
            } else {
                assert_eq!(sample.unwrap().state, SyncState::Playing);
                assert_eq!(tv.release.delay(at), 150);
            }
        }
        assert!(tv.measure(&plan, Told::default(), false, 2800).unwrap().is_none());
        assert!(tv.ready);
        assert_eq!(tv.measure(&plan, buffering, false, 3000).unwrap().unwrap().state, SyncState::Buffering);
        for at in [4100, 13000, 21500] {
            let told = read_notice(&super::super::tests::info(598.5, 600., 0.));
            assert_eq!(tv.measure(&plan, told, true, at).unwrap().unwrap().state, SyncState::Ended);
            assert_eq!(tv.last_good, at);
        }
    }

    #[tokio::test]
    async fn waiting_for_release_or_next_keeps_the_session_and_a_fresh_progress_deadline() {
        let (mut session, tell, mut device) = super::super::tests::session();
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        session.context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(6)));
        let mut tv = Transport::new(session, media(90000));
        let plan = plan();
        tv.ready = true;
        tv.release.frozen = plan.position_ms;
        tv.lead = 16000;
        assert_eq!(tv.wait(&plan), FEEDBACK_EVERY);
        clock.advance(Duration::from_millis(16980));
        assert!(tv.poll(&plan).await.unwrap().is_none());
        assert_eq!(tv.wait(&plan), Duration::from_millis(20));
        clock.advance(Duration::from_millis(20));
        let server = async {
            let _ = super::super::tests::next_command(&mut device).await;
            let (feedback, _) = super::super::tests::next_command(&mut device).await;
            assert!(feedback.starts_with("POST /feedback "));
        };
        let client = async {
            assert!(tv.poll(&plan).await.unwrap().is_none());
            assert_eq!(tv.last_good, 17000);
            tv.ended = true;
            let time = Duration::from_secs(17);
            tv.requests.next(time);
            let reply = super::super::tests::info(600., 600., 0.);
            tell.send(Some(reply.clone())).await.unwrap();
            assert_eq!(tv.poll(&plan).await.unwrap().unwrap().state, SyncState::Ended);
            // A seek back can now measure the same receiver again.
            tv.requests.next(time);
            assert_eq!(tv.requests.reply(&reply), Some(true));
            drop(tell);
            assert!(tv.poll(&plan).await.is_err());
        };
        tokio::join!(server, client);
    }

    #[tokio::test]
    async fn a_rolling_live_position_can_be_more_than_a_day_from_the_first_segment() {
        let (session, _tell, _device) = super::super::tests::session();
        let mut tv = Transport::new(session, media(0));
        let mut plan = plan();
        let origin = 86_400_000;
        plan.position_ms = origin + 4500;
        plan.live = Some(targets::LivePlan {
            channel: Uuid::nil(),
            name: String::new(),
            number: None,
            playback: Uuid::nil(),
            stream: String::new(),
            first: 50000,
            origin_ms: origin,
            start_ms: origin,
            edge_ms: origin + 10000,
        });
        plan.mode = SyncMode::Prepare;
        tv.rate = 0;
        let mut notice = read_notice(&super::super::tests::info(4.5, 600., 0.));
        notice.position_ms = Some(plan.position_ms);
        let _ = tv.measure(&plan, notice.clone(), true, 1000).unwrap();
        let reading = tv.measure(&plan, notice, true, 1200).unwrap().unwrap();
        assert_eq!(reading.position, plan.position_ms);
        assert_eq!(reading.state, SyncState::Ready);
    }
}
