//! Automatic quality (playback.md#automatic): Pley's rules (its
//! `docs/QUALITY.md` and its web app's `autoQuality.ts`), run on the
//! server. A player reports what it measures; this decides, for one title,
//! when to step down to a quality, back up, and where to start. Nothing
//! here reads a clock: times come in, as the server's clock's elapsed time.

use std::collections::VecDeque;
use std::time::Duration;

use crate::quality::{Offered, QualityId};

/// A wait for data this long is a play issue; two shorter ones within a
/// minute are one too.
const LONG_WAIT_MS: i64 = 2_000;
const SHORT_WAITS_WITHIN: Duration = Duration::from_secs(60);
/// The Original as the file is moves for a wait only where the network,
/// over the last 2 minutes, isn't shown to carry this many times its
/// bitrate: on one that does, the server is why it waits.
const ORIGINAL_NETWORK: f64 = 1.5;
const ORIGINAL_NETWORK_FOR: Duration = Duration::from_secs(2 * 60);
/// Where nothing measured the network, the Original moves at the second
/// such wait within this.
const ORIGINAL_WAITS_WITHIN: Duration = Duration::from_secs(5 * 60);
/// A wait that begins with this much loaded ahead waits for its decoder,
/// not for data.
const STARVED_MS: i64 = 1_000;
/// A start lowered by the network's memory goes as high as the network
/// carries after this much calm, rather than a quality at a time.
const REMEMBERED_CALM: Duration = Duration::from_secs(20);
/// Delivery under 1.1 seconds a second, with under 10 s ahead and
/// falling, for 15 s: a play issue before it waits.
const DELIVERY_LOW: f64 = 1.1;
const DELIVERY_LOW_FOR: Duration = Duration::from_secs(15);
const DELIVERY_AHEAD_MS: i64 = 10_000;
/// What the network carried over this long is what a step down goes by.
const DELIVERY_WINDOW: Duration = Duration::from_secs(20);
/// The new ceiling keeps a quarter in hand.
const SAFETY: f64 = 0.75;
/// No change comes sooner than this after the last.
const CHANGE_GAP: Duration = Duration::from_secs(20);
/// A step up needs this long without an issue, and this long since the
/// last step down.
const CALM: Duration = Duration::from_secs(3 * 60);
const AFTER_DOWN: Duration = Duration::from_secs(5 * 60);
/// Each step up undone doubles the calm the next waits for, up to this.
const MOST_CALM: Duration = Duration::from_secs(12 * 60);
/// The network must carry this many times the next quality up.
const HEADROOM: f64 = 1.6;
/// A step up a step down undoes this soon was one too far.
const SETTLE: Duration = Duration::from_secs(10 * 60);
/// In several sizes, a wait this long is one the sizes didn't fix (Pley's
/// web player's stall).
const STALL_MS: i64 = 12_000;
/// A decoder falls behind with over 1 % of at least 100 frames dropped in
/// a report (Pley's Android player's, over its 10 seconds).
const DROPPED_SHARE: f64 = 0.01;
const DROPPED_OF_AT_LEAST: u64 = 100;
/// Network figures older than this go.
const KEEP: Duration = Duration::from_secs(6 * 60);
/// Network figures kept at most.
const FIGURES_AT_MOST: usize = 256;

/// What a player measured since its last report (playback.md#automatic).
/// What it can't measure, it leaves out.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Measures {
    /// Milliseconds loaded ahead of where it plays.
    pub buffered_ms: Option<i64>,
    /// Waits for data that ended since the last report.
    pub waits: Vec<Wait>,
    /// A wait for data under way: how long so far.
    pub waiting: Option<Wait>,
    /// Seconds of video arriving per second, over the last 20 seconds.
    pub delivery: Option<f64>,
    /// What it downloaded since the last report.
    pub downloaded: Option<Downloaded>,
    /// Frames dropped, and frames shown and dropped, since the last report.
    pub dropped_frames: Option<u64>,
    pub frames: Option<u64>,
    /// Decoder errors since the last report.
    pub decoder_errors: Option<u32>,
}

/// A wait for data while it was meant to play (not a seek's, a pause's or
/// a new stream's).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wait {
    pub duration_ms: i64,
    /// Milliseconds loaded ahead when it began.
    pub ahead_ms: Option<i64>,
}

/// Bytes downloaded, the time they took from each answer's first byte, and
/// how many answers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Downloaded {
    pub bytes: u64,
    pub ms: u64,
    pub count: u32,
}

/// Why Automatic went below the Original.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lowered {
    Network,
    Device,
}

/// A change Automatic decided on: the player asks to play again, at `to`
/// (`None`: the Original).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub to: Option<QualityId>,
    /// Why it went down; `None` for a step back up.
    pub why: Option<Lowered>,
}

/// How the player is, at a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observed {
    /// Playing, or waiting for data while meant to.
    Playing,
    /// Paused, seeking, or stopped: what it measured starts over.
    Interrupted,
}

/// A quality Automatic can play below the Original, with its bitrate for
/// the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rung {
    id: QualityId,
    kbps: u32,
}

/// The rungs of a copy's offered qualities: highest first, each lower than
/// the one before (a 4K copy's 20 Mbps 1080p is above its 15 Mbps 4K, and
/// left out).
fn rungs(offered: &[Offered]) -> Vec<Rung> {
    let mut out: Vec<Rung> = Vec::new();
    for o in offered {
        if out.last().is_none_or(|last| o.kbps < last.kbps) {
            out.push(Rung { id: o.id, kbps: o.kbps });
        }
    }
    out
}

/// Where Automatic starts on a copy, for a network remembered to carry
/// `remembered` kbps: the highest quality it carries, never below the
/// lowest, where that's slower than the copy (`original_kbps`, when
/// known); else the Original.
pub fn start_at(offered: &[Offered], original_kbps: Option<u32>, remembered: Option<u32>) -> Option<QualityId> {
    let kbps = remembered?;
    let ladder = rungs(offered);
    if ladder.is_empty() || original_kbps.is_some_and(|o| kbps >= o) {
        return None;
    }
    highest_at_most(&ladder, Some(kbps), None).map(|r| r.id)
}

/// The highest rung at or below `ceiling` (any, when `None`) and below
/// `under` when given: at least one step down. The lowest when none is that
/// low; `None` when none is below `under`.
fn highest_at_most(ladder: &[Rung], ceiling: Option<u32>, under: Option<u32>) -> Option<Rung> {
    let below: Vec<Rung> = ladder.iter().copied().filter(|r| under.is_none_or(|u| r.kbps < u)).collect();
    below.iter().copied().find(|r| ceiling.is_none_or(|c| r.kbps <= c)).or(below.last().copied())
}

/// One title's Automatic, carried from session to session as it steps.
#[derive(Debug, Clone)]
pub struct Automatic {
    /// `None`: the Original.
    playing: Option<QualityId>,
    lowered: Option<Lowered>,
    ladder: Vec<Rung>,
    /// What the Original plays at, kbps: the copy's, or the server's own
    /// quality's when it converts it.
    original_kbps: Option<u32>,
    /// The Original plays converted, not as the file is.
    converted: bool,
    /// The stream comes in several sizes the player moves between.
    adaptive: bool,
    /// The player switches streams without going black.
    seamless: bool,

    last_change: Option<Duration>,
    last_down: Option<Duration>,
    last_issue: Option<Duration>,
    pending: Option<Lowered>,
    /// A wait the sizes can't fix, in a stream of several sizes.
    stalled: bool,
    /// The last step up, until a step down or [`SETTLE`] says whether it
    /// held.
    last_up: Option<(Duration, Option<QualityId>)>,
    /// Qualities a step down undid soon after a step up to them.
    too_high: Vec<Option<QualityId>>,
    calm: Duration,
    /// It started lower for the network's memory, and nothing went wrong
    /// since.
    remembered: bool,
    /// It started lower for the network's memory, and hasn't stepped
    /// since.
    from_memory: bool,

    /// Of the wait under way: how much of it counted already, whether it
    /// began with little ahead, came to 2 s, and came on a network nothing
    /// measured.
    wait_counted_ms: i64,
    wait_starved: bool,
    wait_long: bool,
    wait_unmeasured: bool,
    waiting: bool,
    short_waits: Vec<Duration>,
    original_waits: Vec<Duration>,

    delivery: Option<f64>,
    low_from: Option<(Duration, i64)>,
    loads: VecDeque<(Duration, Downloaded)>,
    rates: VecDeque<(Duration, f64)>,

    /// What the network's memory is to keep, since it was last taken:
    /// `Some(None)` to forget it.
    remember: Option<Option<u32>>,
}

impl Automatic {
    /// A title's Automatic, at `playing` (where [`start_at`] put it), with
    /// the copy it plays: `remembered_for` how long ago the network's
    /// memory it started lower for was set.
    pub fn new(now: Duration, playing: Option<QualityId>, remembered_for: Option<Duration>) -> Self {
        let remembered = playing.is_some();
        Self {
            playing,
            lowered: remembered.then_some(Lowered::Network),
            ladder: Vec::new(),
            original_kbps: None,
            converted: false,
            adaptive: false,
            seamless: true,
            last_change: None,
            last_down: remembered.then(|| now.saturating_sub(remembered_for.unwrap_or_default())),
            last_issue: Some(now),
            pending: None,
            stalled: false,
            last_up: None,
            too_high: Vec::new(),
            calm: CALM,
            remembered,
            from_memory: remembered,
            wait_counted_ms: 0,
            wait_starved: true,
            wait_long: false,
            wait_unmeasured: false,
            waiting: false,
            short_waits: Vec::new(),
            original_waits: Vec::new(),
            delivery: None,
            low_from: None,
            loads: VecDeque::new(),
            rates: VecDeque::new(),
            remember: None,
        }
    }

    /// Where it plays now; `None`: the Original.
    pub fn playing(&self) -> Option<QualityId> {
        self.playing
    }

    /// Why it plays below the Original.
    pub fn lowered(&self) -> Option<Lowered> {
        self.lowered
    }

    /// It plays where the network's memory started it, below the
    /// Original, and hasn't stepped since.
    pub fn from_memory(&self) -> bool {
        self.from_memory && self.playing.is_some()
    }

    /// What it plays on a copy offering `offered`: where it is, or the
    /// highest quality at or below it there (another copy may offer
    /// others); the Original when that's lower.
    pub fn on(&self, offered: &[Offered]) -> Option<QualityId> {
        let id = self.playing?;
        if offered.iter().any(|o| o.id == id) {
            return Some(id);
        }
        offered.iter().find(|o| o.kbps <= id.kbps()).or(offered.last()).map(|o| o.id)
    }

    /// A session of the title began, playing `playing` on a copy offering
    /// `offered`: what was measured of the one before goes, but the
    /// network's speed. `original_kbps` is what the Original plays at;
    /// `converted`, whether it's converted.
    pub fn began(
        &mut self,
        playing: Option<QualityId>,
        offered: &[Offered],
        original_kbps: Option<u32>,
        converted: bool,
        adaptive: bool,
        seamless: bool,
    ) {
        if playing.is_none() {
            self.lowered = None;
        }
        self.playing = playing;
        self.ladder = rungs(offered);
        self.original_kbps = original_kbps.filter(|k| *k > 0);
        self.converted = converted;
        self.adaptive = adaptive;
        self.seamless = seamless;
        self.short_waits.clear();
        self.pending = None;
        self.stalled = false;
        self.interrupted();
    }

    /// What the network's memory is to keep, once: `Some(None)` to forget
    /// it.
    pub fn take_remembered(&mut self) -> Option<Option<u32>> {
        self.remember.take()
    }

    /// A report: what the player measured, and whether it plays. A step
    /// when one is due.
    pub fn observe(&mut self, now: Duration, observed: Observed, m: &Measures) -> Option<Step> {
        if observed == Observed::Interrupted {
            self.interrupted();
            return None;
        }
        if let Some(d) = m.downloaded.filter(|d| d.bytes > 0 && d.ms > 0 && d.count > 0) {
            push_bounded(&mut self.loads, (now, d));
        }
        for (i, wait) in m.waits.iter().enumerate() {
            // The first that ended is the one under way at the last report.
            if i > 0 || !self.waiting {
                self.wait_began(wait.ahead_ms);
            }
            self.wait_ended(now, wait.duration_ms);
        }
        if let Some(wait) = m.waiting {
            if !self.waiting {
                self.wait_began(wait.ahead_ms);
            }
            self.wait_goes_on(now, wait.duration_ms);
        } else if self.waiting {
            // The player let go of a wait without ending it (a seek or a
            // pause between reports): it isn't one.
            self.waiting = false;
            self.wait_counted_ms = 0;
            self.wait_long = false;
            self.wait_unmeasured = false;
        }
        if let (Some(delivery), false) = (m.delivery.filter(|d| d.is_finite() && *d >= 0.0), self.adaptive) {
            self.sample(now, delivery, m.buffered_ms.unwrap_or(i64::MAX));
        }
        let dropped = match (m.dropped_frames, m.frames) {
            (Some(dropped), Some(frames)) => {
                frames >= DROPPED_OF_AT_LEAST && dropped as f64 > frames as f64 * DROPPED_SHARE
            }
            _ => false,
        };
        if dropped || m.decoder_errors.is_some_and(|e| e > 0) {
            self.pending = Some(Lowered::Device);
        }
        self.trim(now);
        if !self.seamless {
            // A player that goes black between streams doesn't change
            // stream while it plays (playback.md#automatic); changing the
            // bitrate of the segments not yet made instead isn't built.
            self.pending = None;
            return None;
        }
        self.check(now)
    }

    /// Paused, seeking or stopped: what it was measuring starts over, and
    /// a wait under way isn't one.
    fn interrupted(&mut self) {
        self.waiting = false;
        self.wait_counted_ms = 0;
        self.wait_long = false;
        self.wait_unmeasured = false;
        self.delivery = None;
        self.low_from = None;
    }

    /// The Original as the file is: only a stopped picture the network
    /// caused moves it.
    fn patient(&self) -> bool {
        self.playing.is_none() && !self.converted
    }

    fn wait_began(&mut self, ahead_ms: Option<i64>) {
        self.waiting = true;
        self.wait_counted_ms = 0;
        self.wait_starved = ahead_ms.is_none_or(|a| a < STARVED_MS);
        self.wait_long = false;
        self.wait_unmeasured = false;
    }

    /// The wait under way has lasted `ms`: each 2 s of it is an issue.
    fn wait_goes_on(&mut self, now: Duration, ms: i64) {
        if ms >= STALL_MS {
            self.stalled = true;
        }
        if ms - self.wait_counted_ms >= LONG_WAIT_MS && self.long_wait(now) {
            self.pending.get_or_insert(Lowered::Network);
            self.wait_counted_ms = ms;
        }
    }

    /// The wait under way ended after `ms`.
    fn wait_ended(&mut self, now: Duration, ms: i64) {
        if ms >= STALL_MS {
            self.stalled = true;
        }
        if ms - self.wait_counted_ms >= LONG_WAIT_MS && self.long_wait(now) {
            self.pending.get_or_insert(Lowered::Network);
        }
        let long = self.wait_long;
        self.waiting = false;
        self.wait_counted_ms = 0;
        self.wait_long = false;
        self.wait_unmeasured = false;
        if long || self.patient() {
            return;
        }
        self.short_waits.retain(|t| now.saturating_sub(*t) < SHORT_WAITS_WITHIN);
        self.short_waits.push(now);
        if self.short_waits.len() >= 2 {
            self.pending.get_or_insert(Lowered::Network);
            self.short_waits.clear();
        }
    }

    /// Whether the wait under way, 2 s long by now, is a play issue. At the
    /// Original as the file is, only one that began with little loaded
    /// ahead, on a network not measured at 1.5 times its bitrate; where
    /// nothing measured the network, the second such wait in 5 minutes.
    fn long_wait(&mut self, now: Duration) -> bool {
        self.wait_long = true;
        if !self.patient() {
            return true;
        }
        if !self.wait_starved {
            return false;
        }
        let net = self.network(now.saturating_sub(ORIGINAL_NETWORK_FOR));
        if let (Some(net), Some(original)) = (net, self.original_kbps) {
            return net < ORIGINAL_NETWORK * f64::from(original);
        }
        if !self.wait_unmeasured {
            self.wait_unmeasured = true;
            self.original_waits.retain(|t| now.saturating_sub(*t) < ORIGINAL_WAITS_WITHIN);
            self.original_waits.push(now);
        }
        self.original_waits.len() >= 2
    }

    /// Delivery measured over the last 20 s, with `ahead_ms` loaded ahead.
    fn sample(&mut self, now: Duration, delivery: f64, ahead_ms: i64) {
        self.delivery = Some(delivery);
        // Filling faster than it plays: the network carries at least that.
        if delivery > 1.0
            && let Some(kbps) = self.playing_kbps()
        {
            push_bounded(&mut self.rates, (now, delivery * f64::from(kbps)));
        }
        if delivery < DELIVERY_LOW && ahead_ms < DELIVERY_AHEAD_MS {
            match self.low_from {
                None => self.low_from = Some((now, ahead_ms)),
                Some((from, ahead)) if now.saturating_sub(from) >= DELIVERY_LOW_FOR => {
                    if ahead_ms < ahead && !self.patient() {
                        self.pending.get_or_insert(Lowered::Network);
                    }
                    self.low_from = Some((now, ahead_ms));
                }
                Some(_) => {}
            }
        } else {
            self.low_from = None;
        }
    }

    /// The bitrate playing now, kbps; `None` for an Original of unknown
    /// bitrate.
    fn playing_kbps(&self) -> Option<u32> {
        match self.playing {
            Some(id) => Some(self.ladder.iter().find(|r| r.id == id).map_or(id.kbps(), |r| r.kbps)),
            None => self.original_kbps,
        }
    }

    /// How fast the network carried data since `since`, kbps: what at
    /// least two downloads took, or the median of what delivery showed,
    /// whichever is more; `None` when nothing says.
    fn network(&self, since: Duration) -> Option<f64> {
        let (mut bytes, mut ms, mut count) = (0u64, 0u64, 0u32);
        for (at, d) in &self.loads {
            if *at >= since {
                bytes = bytes.saturating_add(d.bytes);
                ms = ms.saturating_add(d.ms);
                count = count.saturating_add(d.count);
            }
        }
        let mut best = (count >= 2 && ms > 0).then(|| bytes as f64 * 8.0 / ms as f64);
        let mut said: Vec<f64> = self.rates.iter().filter(|(at, _)| *at >= since).map(|(_, k)| *k).collect();
        if !said.is_empty() {
            said.sort_by(f64::total_cmp);
            let median = said[said.len() / 2];
            if best.is_none_or(|b| median > b) {
                best = Some(median);
            }
        }
        best
    }

    /// A step down after a play issue, a step back up after a calm spell,
    /// or nothing.
    fn check(&mut self, now: Duration) -> Option<Step> {
        let stalled = std::mem::take(&mut self.stalled);
        if let Some(issue) = self.pending.take() {
            self.last_issue = Some(now);
            self.remembered = false;
            // In several sizes the player answers the network itself; only
            // a long stall and the decoder are this one's.
            if self.adaptive && issue == Lowered::Network && !stalled {
                return None;
            }
            if self.last_change.is_some_and(|at| now.saturating_sub(at) < CHANGE_GAP) {
                return None;
            }
            return self.step_down(now, issue);
        }
        self.step_up(now)
    }

    fn step_down(&mut self, now: Duration, why: Lowered) -> Option<Step> {
        let kbps = self.playing_kbps();
        let net = self.network(now.saturating_sub(DELIVERY_WINDOW));
        let ceiling = match kbps {
            Some(kbps) => {
                let delivery = match why {
                    Lowered::Device => 1.0,
                    Lowered::Network => {
                        self.delivery.or(net.map(|n| n / f64::from(kbps.max(1)))).unwrap_or(1.0).min(1.0)
                    }
                };
                Some((f64::from(kbps) * delivery * SAFETY).round() as u32)
            }
            // An Original of unknown bitrate: what the network carries.
            None => net.map(|n| (n * SAFETY).round() as u32),
        };
        let target = highest_at_most(&self.ladder, ceiling, kbps)?;
        if Some(target.id) == self.playing {
            return None;
        }
        // Down again from where it just stepped up to: one step too far.
        if let Some((at, to)) = self.last_up
            && to == self.playing
            && now.saturating_sub(at) < SETTLE
        {
            self.too_high.push(self.playing);
            self.calm = (self.calm * 2).min(MOST_CALM);
        }
        self.last_up = None;
        self.from_memory = false;
        self.playing = Some(target.id);
        self.lowered = Some(why);
        self.last_change = Some(now);
        self.last_down = Some(now);
        self.interrupted();
        if why == Lowered::Network {
            self.remember = Some(Some(ceiling.map_or(target.kbps, |c| c.max(target.kbps))));
        }
        Some(Step { to: Some(target.id), why: Some(why) })
    }

    fn step_up(&mut self, now: Duration) -> Option<Step> {
        let playing = self.playing?;
        let calm_from = self.last_issue.max(self.last_change).unwrap_or_default();
        let calm_for = now.saturating_sub(calm_from);
        let since_down = self.last_down.map_or(Duration::MAX, |d| now.saturating_sub(d));
        let calm = if self.remembered {
            calm_for >= REMEMBERED_CALM
        } else {
            calm_for >= self.calm && since_down >= AFTER_DOWN
        };
        if !calm {
            return None;
        }
        let net = self.network(calm_from)?;
        // One quality up; from a start lowered by the network's memory,
        // the highest the network carries.
        // Where it is on the ladder, by bitrate: a quality the copy offers
        // that isn't a rung (a 4K copy's 20 Mbps 1080p) sits among them.
        let kbps = self.playing_kbps().unwrap_or(playing.kbps());
        let at = self.ladder.iter().position(|r| r.id == playing || r.kbps <= kbps).unwrap_or(self.ladder.len());
        let mut to: Option<Option<QualityId>> = None;
        for i in (0..at).rev().map(Some).chain(std::iter::once(None)) {
            let next = i.and_then(|i| self.ladder.get(i)).copied();
            let need = next.map(|r| r.kbps).or(self.original_kbps);
            let id = next.map(|r| r.id);
            match need {
                Some(need) if !self.too_high.contains(&id) && net >= HEADROOM * f64::from(need) => to = Some(id),
                _ => break,
            }
            if !self.remembered {
                break;
            }
        }
        let to = to?;
        self.remembered = false;
        self.from_memory = false;
        self.playing = to;
        self.last_change = Some(now);
        self.last_up = Some((now, to));
        self.interrupted();
        match to {
            None => {
                self.lowered = None;
                self.remember = Some(None);
            }
            Some(id) if self.lowered == Some(Lowered::Network) => {
                // The network carries this one now: the next title starts
                // here rather than lower.
                self.remember = Some(Some(self.ladder.iter().find(|r| r.id == id).map_or(id.kbps(), |r| r.kbps)));
            }
            Some(_) => {}
        }
        Some(Step { to, why: None })
    }

    fn trim(&mut self, now: Duration) {
        while self.loads.front().is_some_and(|(at, _)| now.saturating_sub(*at) > KEEP) {
            self.loads.pop_front();
        }
        while self.rates.front().is_some_and(|(at, _)| now.saturating_sub(*at) > KEEP) {
            self.rates.pop_front();
        }
    }
}

fn push_bounded<T>(list: &mut VecDeque<T>, item: T) {
    if list.len() >= FIGURES_AT_MOST {
        list.pop_front();
    }
    list.push_back(item);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quality::{CopySize, offered};

    const S: Duration = Duration::from_secs(1);

    /// A 1080p copy at 20 Mbps: 15, 12, 8, 4 and 2 Mbps below it.
    fn hd() -> Vec<Offered> {
        offered(CopySize { width: Some(1920), height: Some(1080), bitrate: Some(20_000_000) })
    }

    /// Automatic at the Original of the copy, played as it is.
    fn original() -> Automatic {
        let mut a = Automatic::new(Duration::ZERO, None, None);
        a.began(None, &hd(), Some(20_000), false, false, true);
        a
    }

    fn at(secs: u64) -> Duration {
        S * u32::try_from(secs).unwrap()
    }

    fn waited(ms: i64, ahead: i64) -> Measures {
        Measures { waits: vec![Wait { duration_ms: ms, ahead_ms: Some(ahead) }], ..Measures::default() }
    }

    fn loaded(kbps: u64) -> Measures {
        // Ten seconds of downloads at `kbps`, in five answers.
        Measures {
            downloaded: Some(Downloaded { bytes: kbps * 10_000 / 8, ms: 10_000, count: 5 }),
            ..Measures::default()
        }
    }

    #[test]
    fn the_original_as_it_is_moves_only_for_a_long_wait_on_a_slow_network() {
        let mut a = original();
        // Short waits don't move it.
        assert_eq!(a.observe(at(30), Observed::Playing, &waited(500, 0)), None);
        assert_eq!(a.observe(at(40), Observed::Playing, &waited(500, 0)), None);
        // A long one on a network that carries 30 Mbps: the server's to blame.
        a.observe(at(50), Observed::Playing, &loaded(30_000));
        assert_eq!(a.observe(at(60), Observed::Playing, &waited(3_000, 0)), None);
        // On one that carries 10 Mbps, it steps down: 20 × (10/20) × 0.75 = 7.5.
        let mut a = original();
        a.observe(at(50), Observed::Playing, &loaded(10_000));
        let step = a.observe(at(60), Observed::Playing, &waited(3_000, 0)).unwrap();
        assert_eq!(step, Step { to: Some(QualityId::M4), why: Some(Lowered::Network) });
        assert_eq!(a.take_remembered(), Some(Some(7_500)), "the network's memory");
    }

    #[test]
    fn a_wait_with_data_loaded_ahead_waits_for_the_decoder() {
        let mut a = original();
        a.observe(at(50), Observed::Playing, &loaded(10_000));
        assert_eq!(a.observe(at(60), Observed::Playing, &waited(3_000, 4_000)), None);
    }

    #[test]
    fn with_nothing_measured_the_second_long_wait_in_five_minutes_moves_it() {
        let mut a = original();
        assert_eq!(a.observe(at(30), Observed::Playing, &waited(3_000, 0)), None);
        let step = a.observe(at(200), Observed::Playing, &waited(3_000, 0)).unwrap();
        // Nothing measured: 20 × 1 × 0.75 = 15.
        assert_eq!(step.to, Some(QualityId::M15));
    }

    #[test]
    fn a_wait_counts_once_it_reaches_two_seconds_whether_or_not_it_ended() {
        let going = |ms| Measures { waiting: Some(Wait { duration_ms: ms, ahead_ms: Some(0) }), ..Measures::default() };
        let mut a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        a.began(Some(QualityId::M12), &hd(), Some(20_000), false, false, true);
        let step = a.observe(at(30), Observed::Playing, &going(2_100)).unwrap();
        assert_eq!(step.to, Some(QualityId::M8), "under way");
        let mut a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        a.began(Some(QualityId::M12), &hd(), Some(20_000), false, false, true);
        assert_eq!(a.observe(at(30), Observed::Playing, &going(1_500)), None);
        assert!(a.observe(at(31), Observed::Playing, &waited(2_500, 0)).is_some(), "the same wait, ended");
    }

    #[test]
    fn a_conversion_steps_down_for_slow_delivery_and_short_waits() {
        let mut a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        a.began(Some(QualityId::M12), &hd(), Some(20_000), false, false, true);
        let slow = |ahead| Measures { delivery: Some(0.8), buffered_ms: Some(ahead), ..Measures::default() };
        assert_eq!(a.observe(at(30), Observed::Playing, &slow(8_000)), None);
        assert_eq!(a.observe(at(40), Observed::Playing, &slow(7_000)), None, "not yet 15 s");
        let step = a.observe(at(50), Observed::Playing, &slow(6_000)).unwrap();
        // 12 × 0.8 × 0.75 = 7.2: 4 Mbps.
        assert_eq!(step.to, Some(QualityId::M4));
        let mut a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        a.began(Some(QualityId::M12), &hd(), Some(20_000), false, false, true);
        assert_eq!(a.observe(at(30), Observed::Playing, &waited(500, 0)), None);
        assert!(a.observe(at(50), Observed::Playing, &waited(500, 0)).is_some(), "two in a minute");
    }

    #[test]
    fn no_change_comes_within_twenty_seconds_of_the_last() {
        let mut a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        a.began(Some(QualityId::M12), &hd(), Some(20_000), true, false, true);
        assert!(a.observe(at(30), Observed::Playing, &waited(3_000, 0)).is_some());
        a.began(Some(QualityId::M8), &hd(), Some(20_000), true, false, true);
        assert_eq!(a.observe(at(40), Observed::Playing, &waited(3_000, 0)), None);
        assert!(a.observe(at(55), Observed::Playing, &waited(3_000, 0)).is_some());
    }

    #[test]
    fn it_steps_back_up_after_calm_minutes_and_settles_where_it_was_undone() {
        let mut a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        a.began(Some(QualityId::M12), &hd(), Some(20_000), true, false, true);
        let down = a.observe(at(10), Observed::Playing, &waited(3_000, 0)).unwrap();
        assert_eq!(down.to, Some(QualityId::M8));
        a.began(down.to, &hd(), Some(20_000), true, false, true);
        // Calm, on a network carrying 20 Mbps: 1.6 × 12 = 19.2.
        for t in (20..300).step_by(10) {
            let step = a.observe(at(t), Observed::Playing, &loaded(20_000));
            assert_eq!(step, None, "not before 5 minutes after the step down, at {t}");
        }
        let up = a.observe(at(310), Observed::Playing, &loaded(20_000)).unwrap();
        assert_eq!(up, Step { to: Some(QualityId::M12), why: None });
        a.began(up.to, &hd(), Some(20_000), true, false, true);
        // Undone soon after: 12 isn't tried again, and the calm doubles.
        let down = a.observe(at(400), Observed::Playing, &waited(3_000, 0)).unwrap();
        assert_eq!(down.to, Some(QualityId::M8));
        a.began(down.to, &hd(), Some(20_000), true, false, true);
        for t in (410..2_000).step_by(10) {
            assert_eq!(a.observe(at(t), Observed::Playing, &loaded(40_000)), None, "settled, at {t}");
        }
    }

    #[test]
    fn a_start_lowered_by_memory_goes_as_high_as_the_network_carries_after_twenty_seconds() {
        let start = start_at(&hd(), Some(20_000), Some(5_000));
        assert_eq!(start, Some(QualityId::M4));
        assert_eq!(start_at(&hd(), Some(20_000), Some(25_000)), None, "faster than the copy");
        assert_eq!(start_at(&hd(), Some(20_000), Some(500)), Some(QualityId::M2), "never below the lowest");
        let mut a = Automatic::new(at(100), start, Some(at(60)));
        a.began(start, &hd(), Some(20_000), true, false, true);
        assert_eq!(a.lowered(), Some(Lowered::Network));
        assert!(a.from_memory(), "started where the network's memory put it");
        assert_eq!(a.observe(at(110), Observed::Playing, &loaded(40_000)), None);
        let up = a.observe(at(125), Observed::Playing, &loaded(40_000)).unwrap();
        // 40 carries 1.6 × 20 = 32: the Original, in one step.
        assert_eq!(up, Step { to: None, why: None });
        assert!(!a.from_memory(), "stepped since");
        assert_eq!(a.take_remembered(), Some(None), "back to the Original: forgotten");
    }

    #[test]
    fn several_sizes_leave_the_network_to_the_player_but_a_long_stall() {
        let mut a = Automatic::new(Duration::ZERO, None, None);
        a.began(None, &hd(), Some(20_000), true, true, true);
        assert_eq!(a.observe(at(30), Observed::Playing, &waited(3_000, 0)), None);
        assert!(a.observe(at(60), Observed::Playing, &waited(13_000, 0)).is_some());
    }

    #[test]
    fn a_decoder_that_falls_behind_lowers_it_for_the_device() {
        let mut a = original();
        let dropping = Measures { dropped_frames: Some(20), frames: Some(240), ..Measures::default() };
        let step = a.observe(at(30), Observed::Playing, &dropping).unwrap();
        assert_eq!(step, Step { to: Some(QualityId::M15), why: Some(Lowered::Device) });
        assert_eq!(a.take_remembered(), None, "not the network's");
        let mut a = original();
        let few = Measures { dropped_frames: Some(1), frames: Some(240), ..Measures::default() };
        assert_eq!(a.observe(at(30), Observed::Playing, &few), None);
    }

    #[test]
    fn a_player_that_goes_black_between_streams_isnt_moved() {
        let mut a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        a.began(Some(QualityId::M12), &hd(), Some(20_000), true, false, false);
        assert_eq!(a.observe(at(30), Observed::Playing, &waited(3_000, 0)), None);
    }

    #[test]
    fn a_pause_starts_the_wait_over() {
        let mut a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        a.began(Some(QualityId::M12), &hd(), Some(20_000), true, false, true);
        let going = Measures { waiting: Some(Wait { duration_ms: 1_500, ahead_ms: Some(0) }), ..Measures::default() };
        assert_eq!(a.observe(at(30), Observed::Playing, &going), None);
        a.observe(at(31), Observed::Interrupted, &Measures::default());
        // Another wait, not the one before going on.
        let again = Measures { waiting: Some(Wait { duration_ms: 1_000, ahead_ms: Some(0) }), ..Measures::default() };
        assert_eq!(a.observe(at(32), Observed::Playing, &again), None);
    }

    #[test]
    fn a_wait_the_player_let_go_of_isnt_carried_into_the_next() {
        let mut a = original();
        // One long wait, nothing measured: the first of two.
        assert_eq!(a.observe(at(10), Observed::Playing, &waited(3_000, 0)), None);
        let going = Measures { waiting: Some(Wait { duration_ms: 1_500, ahead_ms: Some(0) }), ..Measures::default() };
        assert_eq!(a.observe(at(20), Observed::Playing, &going), None);
        // The player dropped it: the next wait began with data ahead, and
        // waits for the decoder.
        assert_eq!(a.observe(at(21), Observed::Playing, &Measures::default()), None);
        assert_eq!(a.observe(at(22), Observed::Playing, &waited(3_000, 4_000)), None);
    }

    #[test]
    fn a_quality_between_rungs_steps_up_to_the_rung_above() {
        // A 4K copy: its 20 Mbps 1080p sits between 30 and 15 Mbps 4K.
        let uhd = offered(CopySize { width: Some(3840), height: Some(2160), bitrate: Some(40_000_000) });
        assert!(uhd.iter().any(|o| o.id == QualityId::M20));
        let mut a = Automatic::new(Duration::ZERO, None, None);
        a.began(Some(QualityId::M20), &uhd, Some(40_000), false, false, true);
        let up = a.observe(at(200), Observed::Playing, &loaded(60_000)).unwrap();
        assert_eq!(up.to, Some(QualityId::M30));
    }

    #[test]
    fn another_copy_plays_the_nearest_quality_it_offers() {
        let a = Automatic::new(Duration::ZERO, Some(QualityId::M12), None);
        let sd = offered(CopySize { width: Some(1280), height: Some(720), bitrate: Some(6_000_000) });
        assert_eq!(a.on(&hd()), Some(QualityId::M12));
        assert_eq!(a.on(&sd), Some(QualityId::M4));
    }
}
