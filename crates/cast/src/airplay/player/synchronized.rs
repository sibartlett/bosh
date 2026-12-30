//! Timed AirPlay video. A successful setRate says nothing about when a
//! receiver actually moves. Schedule the command on the server's clock,
//! then measure the movement on that same clock.

use super::*;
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

#[derive(Default)]
struct Release {
    // Keep cold starts, repeated resumes and releases after a seek apart.
    delays: [Option<i64>; 3],
    kind: usize,
    sent: i64,
    frozen: i64,
    samples: Vec<i64>,
}

impl Release {
    fn delay(&self) -> i64 {
        self.delays[self.kind].or(self.delays[1]).or(self.delays[0]).unwrap_or(0)
    }

    fn when(&self, plan: &SyncPlan) -> i64 {
        // A TV that froze a frame late must also be released later.
        plan.at_ms + (self.frozen - plan.position_ms).clamp(-250, 250) - self.delay()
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
                let estimate = &mut self.delays[self.kind];
                *estimate = Some(estimate.map_or(measured, |old| old + (measured - old).clamp(-80, 80) * 3 / 10));
            }
        }
    }
}

pub(crate) struct Transport<S> {
    session: Session<S>,
    item: String,
    url: String,
    sequence: u64,
    feedback: i64,
    release: Release,
    position: i64,
    revision: Option<u64>,
    rate: i32,
    changed: i64,
    last: Option<(i64, i64)>,
    moving: u8,
    ready: bool,
    sought: bool,
    last_good: i64,
}

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> Transport<S> {
    pub fn new(session: Session<S>, media: Media) -> Self {
        Self {
            item: uuid(&session.context),
            session,
            url: media.url,
            sequence: 0,
            feedback: 0,
            release: Release::default(),
            position: media.start_ms,
            revision: None,
            rate: 0,
            changed: 0,
            last: None,
            moving: 0,
            ready: false,
            sought: false,
            last_good: 0,
        }
    }

    fn now(&self) -> i64 {
        context::ms(self.session.context.clock().elapsed())
    }

    pub async fn load(&mut self) -> io::Result<()> {
        // Check fractional command support with an empty queue. Never
        // play a bit of the person's movie as a calibration signal.
        self.session.command(rate(0.995)).await?;
        self.session.command(rate(0.)).await?;
        self.session.command(insert(&self.item, &self.url, Some(self.position))).await?;
        for command in properties(&self.item) {
            self.session.command(command).await?;
        }
        self.speed(0).await
    }

    async fn speed(&mut self, per_mille: i32) -> io::Result<()> {
        self.changed = self.now();
        self.session.command(rate(f64::from(per_mille) / 1000.)).await?;
        self.rate = per_mille;
        self.last = None;
        self.moving = 0;
        Ok(())
    }

    async fn seek(&mut self, position: i64) -> io::Result<()> {
        let next = uuid(&self.session.context);
        self.session.command(insert(&next, &self.url, Some(position))).await?;
        self.session
            .command(dict([
                ("type", "removePlayQueueItem".into()),
                ("item", dict([("uuid", self.item.clone().into())])),
            ]))
            .await?;
        self.item = next;
        self.position = position;
        self.release.kind = 2;
        self.sought = true;
        self.speed(0).await
    }

    // Only waiting between commands may be interrupted by a plan update.
    // Canceling a partially written request would corrupt the channel.
    pub async fn apply(&mut self, plan: &SyncPlan) -> io::Result<()> {
        if self.revision == Some(plan.revision) {
            if plan.mode == SyncMode::Play && self.rate != 0 && self.rate != plan.rate_per_mille {
                self.speed(plan.rate_per_mille).await?;
            }
            return Ok(());
        }
        self.revision = Some(plan.revision);
        self.sought = false;
        if self.rate != 0 {
            self.speed(0).await?;
            self.release.kind = 1;
        }
        let held = self.ready && (self.position - plan.position_ms).abs() <= 250;
        if !held && self.position != plan.position_ms {
            self.seek(plan.position_ms).await?;
        }
        self.ready = held && plan.mode == SyncMode::Play;
        self.last = None;
        self.changed = self.now();
        self.last_good = self.changed;
        Ok(())
    }

    pub fn wait(&self, plan: &SyncPlan) -> Duration {
        if self.ready && self.rate == 0 && plan.mode == SyncMode::Play {
            return Duration::from_millis((self.release.when(plan) - self.now()).max(0) as u64);
        }
        POLL
    }

    pub async fn poll(&mut self, plan: &SyncPlan) -> io::Result<Option<Sample>> {
        if self.ready && self.rate == 0 && plan.mode == SyncMode::Play && self.now() >= self.release.when(plan) {
            self.release.sent = self.now();
            self.release.samples.clear();
            self.speed(1000).await?;
            return Ok(None);
        }
        let now = self.now();
        if now - self.last_good > 15_000 && self.rate != 0 {
            return Err(invalid("AirPlay stopped reporting progress"));
        }
        if now - self.feedback >= context::ms(FEEDBACK_EVERY) {
            self.session.control.request("POST", "/feedback", true, &[], &[]).await?;
            self.feedback = now;
        }
        self.sequence += 1;
        let start = self.now();
        self.session.command(info_request(self.sequence)).await?;
        loop {
            let notice =
                self.session.notices.recv().await.flatten().ok_or_else(|| invalid("event connection closed"))?;
            let end = self.now();
            let told = read_notice(&notice);
            if told.failed || told.item_changed.as_ref().is_some_and(|id| id.as_ref() != Some(&self.item)) {
                return Err(invalid("AirPlay item ended or was replaced"));
            }
            // Only one request can be outstanding. Some receivers omit
            // its id, in which case require an explicit response.
            let response = notice.get("kind").and_then(Value::as_string) == Some("response");
            if notice.get("messageID").map_or(!response, |v| v.as_unsigned_integer() != Some(self.sequence))
                || (!notice.contains_key("info") && !response)
            {
                continue;
            }
            if end - start >= MAX_ROUND_TRIP {
                self.last = None;
                self.moving = 0;
                return Ok(None);
            }
            let info = notice.get("info").and_then(Value::as_dictionary).unwrap_or(&notice);
            let ready = info.get("readyToPlay").and_then(Value::as_boolean) == Some(true) || told.duration_ms.is_some();
            if self.rate == 0
                && told.rate == Some(0.)
                && ready
                && !self.sought
                && told.position_ms.is_some_and(|p| p.abs_diff(plan.position_ms) > 250)
            {
                self.seek(plan.position_ms).await?;
                return Ok(None);
            }
            return self.measure(plan, told, ready, start + (end - start) / 2);
        }
    }

    fn measure(&mut self, plan: &SyncPlan, told: Told, ready: bool, at: i64) -> io::Result<Option<Sample>> {
        let position = told.position_ms.filter(|p| (0..=86_400_000).contains(p));
        let rate = told.rate.filter(|r| r.is_finite() && (0.0..=2.).contains(r)).map(|r| (r * 1000.).round() as i32);
        let previous = self.last;
        let stalled = at - self.changed > 1500;
        let buffering = told.state == Some(State::Buffering);
        let (Some(position), Some(rate)) = (position, rate) else {
            if stalled && !buffering {
                return Err(invalid("missing AirPlay timing"));
            }
            return Ok(None);
        };
        self.position = position;
        let sample = |state| Some(Sample { at, position, rate, state, delay: self.release.delay() as u32 });
        if self.rate != 0 && rate == 0 && told.duration_ms.is_some_and(|d| position >= d - 500) && at >= plan.at_ms {
            return Ok(sample(SyncState::Ended));
        }
        if buffering || !ready || rate != self.rate {
            self.last = None;
            self.moving = 0;
            if stalled && !buffering && rate != self.rate {
                return Err(invalid("AirPlay rate was ignored"));
            }
            if stalled && self.rate != 0 {
                return Ok(sample(SyncState::Buffering));
            }
            return Ok(None);
        }
        self.last = Some((at, position));
        if self.rate == 0 {
            if position.abs_diff(plan.position_ms) > 250 {
                if !self.sought {
                    return Ok(None);
                }
                if stalled {
                    return Err(invalid("AirPlay seek was ignored"));
                }
                return Ok(None);
            }
            if previous.is_some_and(|(t, p)| at > t && p.abs_diff(position) <= 10) {
                self.ready = true;
                self.release.frozen = position;
                return Ok((plan.mode != SyncMode::Play).then_some(Sample {
                    at,
                    position,
                    rate,
                    state: SyncState::Ready,
                    delay: self.release.delay() as u32,
                }));
            }
            return Ok(None);
        }
        // An isolated jump to a seek target isn't evidence of playback.
        let moving = previous.is_some_and(|(t, p)| {
            let dt = at - t;
            let advance = position - p;
            (45..=500).contains(&dt) && advance > 40 && (advance - dt * i64::from(rate) / 1000).abs() <= 18.min(dt / 5)
        });
        self.moving = if moving { self.moving.saturating_add(1) } else { 0 };
        if self.moving < 2 {
            if stalled && previous.is_some_and(|(t, p)| at > t && position == p) {
                return Ok(sample(SyncState::Buffering));
            }
            return Ok(None);
        }
        if at < plan.at_ms {
            return Ok(None);
        }
        self.last_good = at;
        if rate == 1000 && self.changed == self.release.sent {
            self.release.observe(at, position);
        }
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

    fn plan() -> SyncPlan {
        SyncPlan {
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

    #[test]
    fn release_uses_three_consistent_readings_and_the_frozen_frame() {
        let mut timing = Release { sent: 500, frozen: 90020, ..Release::default() };
        assert_eq!(timing.when(&plan()), 1020);
        for (at, position) in [(700, 90120), (900, 90321), (1100, 90520)] {
            timing.observe(at, position);
        }
        assert_eq!(timing.when(&plan()), 920);
        timing.kind = 2;
        timing.samples.clear();
        for (at, position) in [(700, 90120), (900, 90321), (1100, 90400)] {
            timing.observe(at, position);
        }
        assert_eq!(timing.delays[2], None);
        timing.samples.clear();
        for (at, position) in [(700, 90160), (900, 90361), (1100, 90560)] {
            timing.observe(at, position);
        }
        assert_eq!(timing.when(&plan()), 960);
        timing.kind = 1;
        assert_eq!(timing.when(&plan()), 920);
    }

    #[tokio::test]
    async fn stale_replies_and_isolated_position_jumps_cannot_confirm_a_start() {
        let (mut session, tell, mut device) = super::super::tests::session();
        let clock = Arc::new(context::ManualClock::at_unix_secs(1_795_000_000));
        session.context = Context::new(clock.clone(), Arc::new(context::SeededRandom::new(5)));
        let mut tv = Transport::new(
            session,
            Media {
                url: String::new(),
                content_type: String::new(),
                start_ms: 0,
                title: String::new(),
                subtitle: None,
                fmp4: false,
                live: false,
            },
        );
        tv.rate = 1000;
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
                tell.send(answer(seq - 1, 12.)).await.unwrap();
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
            assert!(tv.measure(&plan, ignored, true, 3000).is_err());
        };
        tokio::join!(server, client);
    }
}
