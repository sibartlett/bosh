//! The server's numbers ([ops.md](../../../specs/ops.md#metrics)), for
//! Activity ([web.md](../../../specs/web.md#activity)): the computer's and
//! Bosh's processor and memory, read every 10 seconds with `sysinfo`; the
//! transcoder's streams and video conversions, and how many of those the
//! hardware makes; what Bosh sent its clients, at home and away
//! ([`crate::traffic`]), and who it's sending to now; the last hour kept in
//! memory, and an average a minute (the bytes sent, added up) kept 30 days
//! in the database for the dashboard; and free space, a row per disk.
//!
//! Bosh is the server's process and every process under it: the managed
//! transcoder and the FFmpeg it runs, added together. The processor is a
//! share of every core, 0 to 100. In a container, memory is against its
//! limit where one is set. They're the whole machine's numbers, never split
//! by account or person.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::watch;

use crate::sessions::Playback;
use crate::traffic::{self, Sending, Traffic};

/// How often the numbers are read.
pub const SAMPLE_EVERY: Duration = Duration::from_secs(10);
/// Samples kept in memory: an hour of them.
pub const HOUR_OF_SAMPLES: usize = 360;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 60 * MINUTE_MS;

/// The numbers at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sample {
    /// When, in ms since 1970.
    pub at: i64,
    /// The processor and memory; `None` where they couldn't be read (the
    /// first read, or a computer that doesn't say). The rest is kept
    /// either way.
    pub measured: Option<Measured>,
    /// Sessions through the transcoder.
    pub streams: u32,
    /// Of them, converting video.
    pub video: u32,
    /// Of those, with the hardware.
    pub hardware: u32,
    /// Bytes Bosh sent its clients since the sample before, at home and
    /// away from home.
    pub sent_home: u64,
    pub sent_away: u64,
}

/// What [`Measure`] reads: the processor and memory.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Measured {
    /// The computer's processor, 0 to 100 of every core.
    pub cpu_computer: f32,
    /// Bosh's: the server, the transcoder and its FFmpeg.
    pub cpu_bosh: f32,
    /// Bytes.
    pub memory_used: u64,
    pub memory_total: u64,
    pub memory_bosh: u64,
}

/// Reads the computer's and Bosh's processor and memory. `None` the first
/// time, when the processor can't be told yet (it's a share of the time
/// since the last read).
pub trait Measure: Send + 'static {
    fn measure(&mut self) -> Option<Measured>;
}

/// [`Measure`] with `sysinfo`'s processor and memory parts only.
pub struct SystemMeasure {
    /// `None` until it's first made, and where it can't be.
    system: Option<sysinfo::System>,
    pid: sysinfo::Pid,
    read_before: bool,
    said: bool,
}

/// Half an hour, in milliseconds.
const HALF_HOUR_MS: i64 = 30 * 60_000;

impl SystemMeasure {
    pub fn new() -> Self {
        Self { system: None, pid: sysinfo::Pid::from_u32(std::process::id()), read_before: false, said: false }
    }
}

impl Default for SystemMeasure {
    fn default() -> Self {
        Self::new()
    }
}

impl Measure for SystemMeasure {
    fn measure(&mut self) -> Option<Measured> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
        if self.system.is_none() {
            match sysinfo::System::new() {
                Ok(system) => self.system = Some(system),
                Err(err) => {
                    if !std::mem::replace(&mut self.said, true) {
                        tracing::warn!("the computer's processor and memory can't be read: {err}");
                    }
                    return None;
                }
            }
        }
        let system = self.system.as_mut()?;
        system.refresh_cpu_usage();
        system.refresh_memory();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            // Without threads: on Linux each would be listed as a process
            // of its own, with the whole process's memory and a share of
            // its processor counted again.
            ProcessRefreshKind::nothing().with_cpu().with_memory().without_tasks(),
        );
        let first = !std::mem::replace(&mut self.read_before, true);
        if first {
            return None;
        }
        let cores = system.cpus().len().max(1) as f32;
        let processes = system.processes();
        let parents: HashMap<sysinfo::Pid, sysinfo::Pid> =
            processes.iter().filter_map(|(pid, p)| p.parent().map(|parent| (*pid, parent))).collect();
        let ours = |mut pid: sysinfo::Pid| {
            // Up its parents, a few levels at most: the server, the
            // transcoder, FFmpeg.
            for _ in 0..8 {
                if pid == self.pid {
                    return true;
                }
                match parents.get(&pid) {
                    Some(parent) => pid = *parent,
                    None => return false,
                }
            }
            false
        };
        let (mut cpu_bosh, mut memory_bosh) = (0f32, 0u64);
        for (pid, process) in processes {
            if process.thread_kind().is_none() && ours(*pid) {
                cpu_bosh += process.cpu_usage();
                memory_bosh = memory_bosh.saturating_add(process.memory());
            }
        }
        // A container's limit, where one is set; else the computer's.
        let (memory_total, memory_used) = match system.cgroup_limits() {
            Some(limits) if limits.total_memory > 0 && limits.total_memory < system.total_memory() => {
                (limits.total_memory, limits.total_memory.saturating_sub(limits.free_memory))
            }
            _ => (system.total_memory(), system.total_memory().saturating_sub(system.available_memory())),
        };
        Some(Measured {
            cpu_computer: system.global_cpu_usage().clamp(0.0, 100.0),
            cpu_bosh: (cpu_bosh / cores).clamp(0.0, 100.0),
            memory_used,
            memory_total,
            memory_bosh,
        })
    }
}

/// A minute being added up from its samples.
#[derive(Debug, Clone, Copy, PartialEq)]
struct MinuteSum {
    minute: i64,
    /// Its samples with the processor and memory read, which its averages
    /// are of.
    measured: u32,
    cpu_computer: f64,
    cpu_bosh: f64,
    memory_used: u128,
    memory_total: Option<u64>,
    memory_bosh: u128,
    streams: u32,
    video: u32,
    hardware: u32,
    sent_home: u64,
    sent_away: u64,
}

impl MinuteSum {
    fn of(sample: &Sample) -> Self {
        let mut sum = Self {
            minute: sample.at - sample.at.rem_euclid(MINUTE_MS),
            measured: 0,
            cpu_computer: 0.0,
            cpu_bosh: 0.0,
            memory_used: 0,
            memory_total: None,
            memory_bosh: 0,
            streams: 0,
            video: 0,
            hardware: 0,
            sent_home: 0,
            sent_away: 0,
        };
        sum.add(sample);
        sum
    }

    fn add(&mut self, sample: &Sample) {
        if let Some(measured) = &sample.measured {
            self.measured += 1;
            self.cpu_computer += f64::from(measured.cpu_computer);
            self.cpu_bosh += f64::from(measured.cpu_bosh);
            self.memory_used += u128::from(measured.memory_used);
            self.memory_total = Some(measured.memory_total);
            self.memory_bosh += u128::from(measured.memory_bosh);
        }
        self.streams = self.streams.max(sample.streams);
        self.video = self.video.max(sample.video);
        self.hardware = self.hardware.max(sample.hardware);
        self.sent_home = self.sent_home.saturating_add(sample.sent_home);
        self.sent_away = self.sent_away.saturating_add(sample.sent_away);
    }

    /// Its averages, and the most at once: no processor or memory where
    /// none of its samples read them.
    fn row(&self) -> Minute {
        let measured = (self.measured > 0).then_some(self.measured);
        let n = |n: u32| f64::from(n);
        let average = |sum: u128, n: u32| i64::try_from(sum / u128::from(n)).unwrap_or(i64::MAX);
        Minute {
            minute: self.minute,
            cpu_computer: measured.map(|m| self.cpu_computer / n(m)),
            cpu_bosh: measured.map(|m| self.cpu_bosh / n(m)),
            memory_used: measured.map(|m| average(self.memory_used, m)),
            memory_total: self.memory_total.map(|total| i64::try_from(total).unwrap_or(i64::MAX)),
            memory_bosh: measured.map(|m| average(self.memory_bosh, m)),
            streams: i64::from(self.streams),
            video: i64::from(self.video),
            hardware: i64::from(self.hardware),
            sent_home: Some(i64::try_from(self.sent_home).unwrap_or(i64::MAX)),
            sent_away: Some(i64::try_from(self.sent_away).unwrap_or(i64::MAX)),
        }
    }
}

/// A minute's averages, as kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Minute {
    pub minute: i64,
    /// The processor and memory, on average; none where they couldn't be
    /// read in it.
    pub cpu_computer: Option<f64>,
    pub cpu_bosh: Option<f64>,
    pub memory_used: Option<i64>,
    pub memory_total: Option<i64>,
    pub memory_bosh: Option<i64>,
    pub streams: i64,
    pub video: i64,
    pub hardware: i64,
    /// Bytes sent in it, at home and away; none in a minute kept before
    /// they were counted.
    pub sent_home: Option<i64>,
    pub sent_away: Option<i64>,
}

/// The dashboard's range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    /// The last 24 hours, by hour.
    Day,
    /// The last 7 days, by day.
    Week,
    /// The last 30 days, by day.
    Month,
}

impl Range {
    pub fn of(code: &str) -> Option<Self> {
        Some(match code {
            "24h" => Self::Day,
            "7d" => Self::Week,
            "30d" => Self::Month,
            _ => return None,
        })
    }
}

/// Plays by how they play, in a bucket: for hours, the most at once; for
/// days, the plays started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ByMethod {
    /// As it is.
    pub direct: u32,
    /// Streamed: copied into a stream, or with its audio converted.
    pub streamed: u32,
    /// Video converted.
    pub video: u32,
}

impl ByMethod {
    fn add(&mut self, method: &str, by: i64) {
        let slot = match method {
            "direct" => &mut self.direct,
            "transcode" => &mut self.video,
            _ => &mut self.streamed,
        };
        *slot = u32::try_from((i64::from(*slot) + by).max(0)).unwrap_or(0);
    }

    pub fn total(&self) -> u32 {
        self.direct + self.streamed + self.video
    }
}

/// One bucket of the dashboard: an hour or a day.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Bucket {
    /// Its start, in ms since 1970.
    pub start: i64,
    pub plays: ByMethod,
    /// Video conversions at once, at most.
    pub video: u32,
    /// The processor, on average; `None` with no samples in it.
    pub cpu_computer: Option<f64>,
    pub cpu_bosh: Option<f64>,
    /// Memory, on average, in bytes.
    pub memory_used: Option<i64>,
    pub memory_total: Option<i64>,
    pub memory_bosh: Option<i64>,
    /// Bytes sent in it, at home and away; `None` with no minutes that
    /// counted them.
    pub sent_home: Option<i64>,
    pub sent_away: Option<i64>,
}

/// The dashboard's numbers over a range.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dashboard {
    pub buckets: Vec<Bucket>,
    /// Minutes with video conversions, and of them, those converting with
    /// the hardware: a share of the conversions.
    pub video_minutes: i64,
    pub hardware_minutes: i64,
    /// Minutes at the limit of video conversions, as it is now.
    pub minutes_at_limit: i64,
    /// The limit of video conversions now; `None` without one.
    pub video_limit: Option<u32>,
    /// The server's time zone, which the buckets' hours and days are in
    /// (an IANA name), for the client to label them by.
    pub time_zone: String,
}

/// The server's numbers. Cheap to clone.
#[derive(Clone)]
pub struct Machine {
    inner: Arc<Inner>,
}

struct Inner {
    playback: Playback,
    hour: Mutex<VecDeque<Sample>>,
    minute: Mutex<Option<MinuteSum>>,
    data: PathBuf,
    traffic: Arc<Traffic>,
    /// What had been sent, at home and away, at the sample before.
    sent: Mutex<(u64, u64)>,
    /// Each client's total at the last tally, and when, and who Bosh was
    /// sending to then.
    tally: Mutex<Tally>,
}

/// Who Bosh is sending to, as of the last [`Machine::tally`].
#[derive(Default)]
struct Tally {
    last: Option<(Duration, HashMap<traffic::Client, u64>)>,
    sending: Vec<Sending>,
}

impl Machine {
    /// The numbers of a server whose data folder is `data`.
    pub fn new(playback: Playback, data: PathBuf) -> Self {
        Self {
            inner: Arc::new(Inner {
                playback,
                hour: Mutex::new(VecDeque::with_capacity(HOUR_OF_SAMPLES)),
                minute: Mutex::new(None),
                data,
                traffic: Traffic::new(),
                sent: Mutex::new((0, 0)),
                tally: Mutex::default(),
            }),
        }
    }

    /// What Bosh sends its clients: the API counts each answer here.
    pub fn traffic(&self) -> &Arc<Traffic> {
        &self.inner.traffic
    }

    /// Who Bosh is sending to now, the busiest first: each client's speed
    /// over the last [`SAMPLE_EVERY`], as of the last tally.
    pub fn sending(&self) -> Vec<Sending> {
        self.inner.tally.lock().unwrap_or_else(PoisonError::into_inner).sending.clone()
    }

    /// Reads each client's total, for who Bosh is sending to: their speeds
    /// since the tally before.
    pub fn tally(&self) {
        let now = self.inner.playback.context().clock().elapsed();
        let mut tally = self.inner.tally.lock().unwrap_or_else(PoisonError::into_inner);
        let before = tally.last.take();
        let totals = self.inner.traffic.clients(before.as_ref().map_or(&HashMap::new(), |(_, totals)| totals));
        let others = u64::try_from(self.inner.traffic.others()).unwrap_or(u64::MAX);
        tally.sending = match &before {
            Some((then, totals_then)) => traffic::rates(totals_then, &totals, now.saturating_sub(*then).as_secs_f64()),
            None => Vec::new(),
        };
        // The line of those past the most counted apart is as many clients
        // as were sent anything.
        if let Some(line) = tally.sending.iter_mut().find(|s| s.client == traffic::Client::default()) {
            line.clients = others.max(1);
        }
        tally.last = Some((now, totals));
    }

    /// The data folder, whose disk free space names.
    pub fn data_folder(&self) -> &Path {
        &self.inner.data
    }

    /// Reads the numbers every [`SAMPLE_EVERY`] with `measure`, until
    /// `stopping`; the minute under way is kept then.
    pub async fn run(self, measure: impl Measure, mut stopping: watch::Receiver<bool>) {
        let measure = Arc::new(Mutex::new(measure));
        // Tallied on its own: a sample waiting on the transcoder or the
        // database doesn't leave who Bosh is sending to as it was.
        let tallying = {
            let machine = self.clone();
            let mut stopping = stopping.clone();
            tokio::spawn(async move {
                let mut every = tokio::time::interval(SAMPLE_EVERY);
                every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    tokio::select! {
                        _ = every.tick() => machine.tally(),
                        () = async { drop(stopping.wait_for(|stop| *stop).await) } => break,
                    }
                }
            })
        };
        let mut every = tokio::time::interval(SAMPLE_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => {}
                () = async { drop(stopping.wait_for(|stop| *stop).await) } => break,
            }
            let measure = measure.clone();
            // Reading every process's numbers is the system's work: off the
            // async threads.
            let measured =
                tokio::task::spawn_blocking(move || measure.lock().unwrap_or_else(PoisonError::into_inner).measure())
                    .await;
            // Taken without the processor and memory where they can't be
            // read: what was sent and the transcoder's numbers are kept
            // either way.
            match measured {
                Ok(measured) => self.take(measured).await,
                Err(err) => {
                    tracing::warn!("the server's numbers can't be read: {err}");
                    self.take(None).await;
                }
            }
        }
        tallying.abort();
        // The minute under way keeps what was sent since its last sample.
        let open = self.inner.minute.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut open) = open {
            let (home, away) = self.sent_since();
            open.sent_home = open.sent_home.saturating_add(home);
            open.sent_away = open.sent_away.saturating_add(away);
            self.keep_minute(&open.row()).await;
        }
    }

    /// What was sent since the sample before, at home and away.
    fn sent_since(&self) -> (u64, u64) {
        let now = self.inner.traffic.sent();
        let mut before = self.inner.sent.lock().unwrap_or_else(PoisonError::into_inner);
        let since = (now.0.saturating_sub(before.0), now.1.saturating_sub(before.1));
        *before = now;
        since
    }

    /// Takes a sample: `measured`, where the processor and memory could be
    /// read, with the transcoder's numbers and what was sent since the
    /// sample before. A minute it finishes is written.
    pub async fn take(&self, measured: Option<Measured>) {
        let (streams, video) = self.inner.playback.conversions_now();
        let hardware = match self.inner.playback.transcoder() {
            Some(transcoder) if video > 0 => match transcoder.status().await {
                Ok(status) => status.hw_processes.min(u32::try_from(video).unwrap_or(u32::MAX)),
                Err(err) => {
                    tracing::debug!("the transcoder's status can't be read: {err}");
                    0
                }
            },
            _ => 0,
        };
        let (sent_home, sent_away) = self.sent_since();
        let sample = Sample {
            at: self.inner.playback.wall_ms(),
            measured,
            streams: u32::try_from(streams).unwrap_or(u32::MAX),
            video: u32::try_from(video).unwrap_or(u32::MAX),
            hardware,
            sent_home,
            sent_away,
        };
        self.record(sample).await;
    }

    /// Keeps `sample` in the hour, and adds it to its minute; a minute it
    /// finishes is written.
    pub async fn record(&self, sample: Sample) {
        {
            let mut hour = self.inner.hour.lock().unwrap_or_else(PoisonError::into_inner);
            while hour.front().is_some_and(|s| s.at <= sample.at - HOUR_MS) || hour.len() >= HOUR_OF_SAMPLES {
                hour.pop_front();
            }
            hour.push_back(sample);
        }
        let done = {
            let mut minute = self.inner.minute.lock().unwrap_or_else(PoisonError::into_inner);
            let this = sample.at - sample.at.rem_euclid(MINUTE_MS);
            match minute.as_mut() {
                Some(open) if open.minute == this => {
                    open.add(&sample);
                    None
                }
                _ => minute.replace(MinuteSum::of(&sample)),
            }
        };
        if let Some(done) = done {
            self.keep_minute(&done.row()).await;
        }
    }

    async fn keep_minute(&self, row: &Minute) {
        let db = self.inner.playback.db();
        let written = async {
            let mut tx = db.write().await?;
            sqlx::query!(
                // A minute already kept (its first part, by a run that
                // stopped within it) is joined, not lost: averaged with
                // this part (or the part that read them, where one
                // didn't), and the most at once of both.
                "INSERT INTO server_minutes
                     (minute, cpu_computer, cpu_bosh, memory_used, memory_total, memory_bosh, streams, video, hardware,
                      sent_home, sent_away)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT (minute) DO UPDATE SET
                     cpu_computer = (COALESCE(cpu_computer, excluded.cpu_computer)
                                     + COALESCE(excluded.cpu_computer, cpu_computer)) / 2,
                     cpu_bosh = (COALESCE(cpu_bosh, excluded.cpu_bosh) + COALESCE(excluded.cpu_bosh, cpu_bosh)) / 2,
                     memory_used = (COALESCE(memory_used, excluded.memory_used)
                                    + COALESCE(excluded.memory_used, memory_used)) / 2,
                     memory_total = COALESCE(excluded.memory_total, memory_total),
                     memory_bosh = (COALESCE(memory_bosh, excluded.memory_bosh)
                                    + COALESCE(excluded.memory_bosh, memory_bosh)) / 2,
                     streams = MAX(streams, excluded.streams),
                     video = MAX(video, excluded.video),
                     hardware = MAX(hardware, excluded.hardware),
                     sent_home = COALESCE(sent_home, 0) + COALESCE(excluded.sent_home, 0),
                     sent_away = COALESCE(sent_away, 0) + COALESCE(excluded.sent_away, 0)",
                row.minute,
                row.cpu_computer,
                row.cpu_bosh,
                row.memory_used,
                row.memory_total,
                row.memory_bosh,
                row.streams,
                row.video,
                row.hardware,
                row.sent_home,
                row.sent_away
            )
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok::<(), db::DbError>(())
        };
        if let Err(err) = written.await {
            tracing::warn!("a minute of the server's numbers can't be kept: {err}");
        }
    }

    /// The latest sample, if one has been taken.
    pub fn now(&self) -> Option<Sample> {
        self.inner.hour.lock().unwrap_or_else(PoisonError::into_inner).back().copied()
    }

    /// The last hour's samples, oldest first.
    pub fn hour(&self) -> Vec<Sample> {
        self.inner.hour.lock().unwrap_or_else(PoisonError::into_inner).iter().copied().collect()
    }

    /// The dashboard's numbers over `range`, in the server's time zone:
    /// 24 hours by hour, the last being this one, or 7 or 30 days by day,
    /// the last being today.
    pub async fn dashboard(&self, range: Range) -> Result<Dashboard, db::DbError> {
        let playback = &self.inner.playback;
        let now = playback.wall_ms();
        let zone = playback.context().zone();
        let starts = bucket_starts(&zone, now, range);
        let from = starts.first().copied().unwrap_or(now);
        // One read: the minutes and the plays agree.
        let mut read = playback.db().read().begin().await?;
        let minutes = minutes(&mut read, from, now).await?;
        let plays = plays_between(&mut read, from, now).await?;
        drop(read);
        let video_limit = playback.conversion_limits().map(|(_, video)| u32::try_from(video).unwrap_or(u32::MAX));
        let mut dashboard = fold(&starts, now, range, &minutes, &plays, video_limit);
        dashboard.time_zone = zone.name().to_owned();
        Ok(dashboard)
    }

    /// The last 24 hours by half hour, the dashboard's hours halved: each
    /// half hour's start, and the minutes in it something played,
    /// whoever's (Activity → Tasks sets them against the minutes
    /// background work ran).
    pub async fn playing_by_half_hour(&self) -> Result<(Vec<i64>, Vec<u32>), db::DbError> {
        let playback = &self.inner.playback;
        let now = playback.wall_ms();
        // Each hour's start, and half past, from the half hour before the
        // first: the 48 up to now, the last being this one.
        let hours = bucket_starts(&playback.context().zone(), now, Range::Day);
        let before = hours.first().map(|first| first - HALF_HOUR_MS);
        let mut starts: Vec<i64> = before
            .into_iter()
            .chain(hours.into_iter().flat_map(|hour| [hour, hour + HALF_HOUR_MS]))
            .filter(|&start| start <= now)
            .collect();
        let extra = starts.len().saturating_sub(48);
        starts.drain(..extra);
        let from = starts.first().copied().unwrap_or(now);
        let mut read = playback.db().read().acquire().await?;
        let spans: Vec<(i64, i64)> = plays_between(&mut read, from, now)
            .await?
            .into_iter()
            .map(|p| (p.started, p.ended.unwrap_or(now)))
            .collect();
        let minutes = jobs::runs::busy_minutes(&starts, now, &spans);
        Ok((starts, minutes))
    }
}

async fn minutes(read: &mut sqlx::SqliteConnection, from: i64, to: i64) -> Result<Vec<Minute>, db::DbError> {
    Ok(sqlx::query_as!(
        Minute,
        r#"SELECT minute, cpu_computer, cpu_bosh, memory_used, memory_total, memory_bosh, streams, video, hardware,
                  sent_home, sent_away
           FROM server_minutes WHERE minute >= ?1 AND minute <= ?2 ORDER BY minute"#,
        from,
        to
    )
    .fetch_all(read)
    .await?)
}

/// Every play that was going between `from` and `to`, whoever's: the
/// dashboard is the whole server's. Plays brought from Plex
/// (moving-in.md#watch-state-and-history) aren't: this server never
/// streamed them.
async fn plays_between(read: &mut sqlx::SqliteConnection, from: i64, to: i64) -> Result<Vec<Span>, db::DbError> {
    Ok(sqlx::query!(
        r#"SELECT started, ended, method FROM history
           WHERE started <= ?2 AND (ended IS NULL OR ended >= ?1) AND plex_play IS NULL"#,
        from,
        to
    )
    .fetch_all(read)
    .await?
    .into_iter()
    .map(|r| Span { started: r.started, ended: r.ended, method: r.method })
    .collect())
}

/// A play's time, for the dashboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) started: i64,
    pub(crate) ended: Option<i64>,
    pub(crate) method: String,
}

/// Where each bucket starts: the last 24 hours' starts, or the last 7 or
/// 30 days' midnights, in `zone`.
fn bucket_starts(zone: &context::Zone, now: i64, range: Range) -> Vec<i64> {
    match range {
        Range::Day => {
            let this_hour = now - now.rem_euclid(HOUR_MS);
            // An hour's start in the zone: a zone half an hour off the hour
            // starts its hours there.
            let offset = zone_offset_ms(zone, now).rem_euclid(HOUR_MS);
            let this_hour = if this_hour + offset > now { this_hour + offset - HOUR_MS } else { this_hour + offset };
            (0..24).rev().map(|n| this_hour - n * HOUR_MS).collect()
        }
        Range::Week | Range::Month => {
            let days = if range == Range::Week { 7 } else { 30 };
            let today = zone.date_at(now);
            (0..days)
                .rev()
                .map(|n| {
                    let day = today.checked_sub(context::jiff::Span::new().days(n)).unwrap_or(today);
                    zone.at(day, 0)
                })
                .collect()
        }
    }
}

/// How far `zone` is from UTC at `at`, in ms: at that moment, not that
/// day's midnight, as a zone's clocks may change by half an hour.
fn zone_offset_ms(zone: &context::Zone, at: i64) -> i64 {
    context::jiff::Timestamp::from_millisecond(at)
        .map(|moment| i64::from(zone.tz().to_offset(moment).seconds()) * 1000)
        .unwrap_or(0)
}

/// The dashboard's buckets from the minutes and plays.
pub(crate) fn fold(
    starts: &[i64],
    now: i64,
    range: Range,
    minutes: &[Minute],
    plays: &[Span],
    video_limit: Option<u32>,
) -> Dashboard {
    let mut buckets: Vec<Bucket> = starts.iter().map(|&start| Bucket { start, ..Bucket::default() }).collect();
    let end_of = |i: usize| starts.get(i + 1).copied().unwrap_or(now.max(starts[i]) + 1);
    let index_of = |at: i64| starts.iter().rposition(|&s| s <= at);
    // The minutes: averages, of those that read the processor and
    // memory, and the most at once.
    let mut sums: Vec<(f64, f64, i128, i128, i128, i64)> = vec![(0.0, 0.0, 0, 0, 0, 0); buckets.len()];
    let mut dashboard = Dashboard { video_limit, ..Dashboard::default() };
    for m in minutes {
        let Some(i) = index_of(m.minute) else { continue };
        if let (Some(cpu_computer), Some(cpu_bosh), Some(used), Some(total), Some(bosh)) =
            (m.cpu_computer, m.cpu_bosh, m.memory_used, m.memory_total, m.memory_bosh)
        {
            let sum = &mut sums[i];
            sum.0 += cpu_computer;
            sum.1 += cpu_bosh;
            sum.2 += i128::from(used);
            sum.3 += i128::from(total);
            sum.4 += i128::from(bosh);
            sum.5 += 1;
        }
        let bucket = &mut buckets[i];
        bucket.video = bucket.video.max(u32::try_from(m.video).unwrap_or(0));
        if m.video > 0 {
            dashboard.video_minutes += m.video;
            dashboard.hardware_minutes += m.hardware.min(m.video);
        }
        if video_limit.is_some_and(|limit| limit > 0 && m.video >= i64::from(limit)) {
            dashboard.minutes_at_limit += 1;
        }
        // Added up: what was sent in the hour or day.
        for (sum, sent) in [(&mut bucket.sent_home, m.sent_home), (&mut bucket.sent_away, m.sent_away)] {
            if let Some(sent) = sent {
                *sum = Some(sum.unwrap_or(0).saturating_add(sent));
            }
        }
    }
    for (bucket, sum) in buckets.iter_mut().zip(&sums) {
        if sum.5 > 0 {
            let n = sum.5;
            bucket.cpu_computer = Some(sum.0 / n as f64);
            bucket.cpu_bosh = Some(sum.1 / n as f64);
            bucket.memory_used = i64::try_from(sum.2 / i128::from(n)).ok();
            bucket.memory_total = i64::try_from(sum.3 / i128::from(n)).ok();
            bucket.memory_bosh = i64::try_from(sum.4 / i128::from(n)).ok();
        }
    }
    // The plays: for hours, the most at once, as they were at that moment;
    // for days, those started in each.
    match range {
        Range::Day => {
            for (i, bucket) in buckets.iter_mut().enumerate() {
                let (start, end) = (starts[i], end_of(i));
                let mut at_start = ByMethod::default();
                let mut events: Vec<(i64, i64, &str)> = Vec::new();
                for play in plays {
                    let ended = play.ended.unwrap_or(now);
                    if play.started >= end || ended < start {
                        continue;
                    }
                    if play.started <= start {
                        at_start.add(&play.method, 1);
                    } else {
                        events.push((play.started, 1, &play.method));
                    }
                    if ended < end && play.ended.is_some() {
                        events.push((ended, -1, &play.method));
                    }
                }
                // Ends before starts at the same moment: one play after
                // another isn't two at once.
                events.sort_by_key(|&(at, by, _)| (at, by));
                let mut now_playing = at_start;
                let mut most = at_start;
                for (_, by, method) in events {
                    now_playing.add(method, by);
                    if now_playing.total() > most.total() {
                        most = now_playing;
                    }
                }
                bucket.plays = most;
            }
        }
        Range::Week | Range::Month => {
            for play in plays {
                if let Some(i) = index_of(play.started)
                    && play.started >= starts[0]
                {
                    buckets[i].plays.add(&play.method, 1);
                }
            }
        }
    }
    dashboard.buckets = buckets;
    dashboard
}

/// What Bosh keeps in a folder, for free space's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kept {
    Data,
    Transcoding,
    Backups,
    Library,
}

/// A disk: its free space, and what Bosh keeps on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub free: u64,
    pub total: u64,
    /// What's on it, each with its folder: the libraries' by name.
    pub holds: Vec<(Kept, Option<String>, PathBuf)>,
}

/// The space free on the disk `path` is on, in bytes; `None` where it
/// can't be read. It looks at the disk, so it blocks.
pub fn free_space(path: &Path) -> Option<u64> {
    free_and_total(path).map(|(free, _)| free)
}

/// Below this much free, or [`STOPS_PERCENT`] of the disk where that's
/// less, converted downloads under way stop (ops.md#disk-space). Fixed: a
/// setting that let them go on would let them fill the disk the database
/// is on.
const STOPS_BYTES: u64 = 1000 * 1000 * 1000;
const STOPS_PERCENT: u32 = 5;

/// When a disk is low (ops.md#disk-space): administrators are warned, and
/// new converted downloads wait. As [`crate::Settings::low_disk`] has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LowDisk {
    /// With less than this free…
    pub bytes: u64,
    /// …or than this share of the disk, in percent, where that's less.
    pub percent: u32,
}

impl LowDisk {
    /// Whether a disk of `total` bytes with `free` left is low: at the
    /// latest once it's [`nearly_full`], however little is set.
    pub fn is(self, free: u64, total: u64) -> bool {
        total > 0 && free < self.bytes.min(share(total, self.percent)).max(stops_below(total))
    }
}

/// Whether a disk of `total` bytes with `free` left is so full that
/// converted downloads under way stop.
pub fn nearly_full(free: u64, total: u64) -> bool {
    total > 0 && free < stops_below(total)
}

fn stops_below(total: u64) -> u64 {
    STOPS_BYTES.min(share(total, STOPS_PERCENT))
}

/// `percent` of `total`.
fn share(total: u64, percent: u32) -> u64 {
    u64::try_from(u128::from(total) * u128::from(percent) / 100).unwrap_or(u64::MAX)
}

/// The space free on the disk `path` is on, and its size, in bytes;
/// `None` where it can't be read. It looks at the disk, so it blocks.
pub fn free_and_total(path: &Path) -> Option<(u64, u64)> {
    space(path).map(|(_, free, total)| (free, total))
}

/// The disk a folder is on, as a look at it found it.
#[derive(Debug, Clone)]
pub struct Room {
    key: DiskKey,
    free: u64,
    total: u64,
}

/// Looks at the disk `path` is on; `None` where it can't be read. It
/// blocks, for as long as a share that stopped answering does.
pub fn room(path: &Path) -> Option<Room> {
    let (key, free, total) = space(path)?;
    #[cfg(unix)]
    let key = DiskKey { btrfs: disks::Btrfs::of(path), ..key };
    Some(Room { key, free, total })
}

/// Free space, a row per disk, for folders and the [`room`] found for each:
/// what Bosh keeps there, a library's with its name.
pub fn disks(folders: impl IntoIterator<Item = ((Kept, Option<String>, PathBuf), Room)>) -> Vec<Disk> {
    let mut found: Vec<(DiskKey, Disk)> = Vec::new();
    for (folder, Room { key, free, total }) in folders {
        match found.iter_mut().find(|(k, _)| same_disk(k, &key)) {
            Some((_, disk)) => disk.holds.push(folder),
            None => found.push((key, Disk { free, total, holds: vec![folder] })),
        }
    }
    let mut disks: Vec<Disk> = found.into_iter().map(|(_, disk)| disk).collect();
    for disk in &mut disks {
        disk.holds.sort();
        disk.holds.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    }
    disks.sort_by_key(|d| d.holds.first().map(|h| h.0));
    disks
}

/// A filesystem as it's told apart: its device, its Btrfs volume, and its
/// size and free blocks.
#[cfg(unix)]
#[derive(Debug, Clone)]
struct DiskKey {
    dev: u64,
    btrfs: Option<disks::Btrfs>,
    /// Its blocks, their size, its files, and its free blocks.
    numbers: (u64, u64, u64, u64),
}
#[cfg(not(unix))]
type DiskKey = String;

/// Whether two folders are on one filesystem. Btrfs subvolumes (a
/// Synology's shared folders) each have a device of their own, so their
/// volumes tell. Elsewhere one filesystem can still have two devices (a
/// union over a disk, two shares of one volume): then they share its size,
/// and its free space, give or take what's written between two reads. Two
/// disks alike in size are rarely within that of each other's free space.
#[cfg(unix)]
fn same_disk(a: &DiskKey, b: &DiskKey) -> bool {
    if a.dev == b.dev {
        return true;
    }
    if let (Some(a), Some(b)) = (&a.btrfs, &b.btrfs) {
        return a.is(b);
    }
    let ((blocks, frsize, files, free), (other_blocks, other_frsize, other_files, other_free)) = (a.numbers, b.numbers);
    // Free space within a thousandth of the disk: what a transcode or a
    // download writes between the two reads.
    let near = free.abs_diff(other_free) <= blocks / 1000;
    blocks == other_blocks && frsize == other_frsize && files == other_files && near
}
#[cfg(not(unix))]
fn same_disk(a: &DiskKey, b: &DiskKey) -> bool {
    a == b
}

/// The disk `path` is on, its free space and size: its Btrfs volume, which
/// takes a look at the mounts, is left to [`room`].
#[cfg(unix)]
fn space(path: &Path) -> Option<(DiskKey, u64, u64)> {
    let stat = rustix::fs::stat(path).ok()?;
    let vfs = rustix::fs::statvfs(path).ok()?;
    let block = vfs.f_frsize.max(1);
    let key = DiskKey {
        dev: stat.st_dev as u64,
        btrfs: None,
        numbers: (vfs.f_blocks, vfs.f_frsize, vfs.f_files, vfs.f_bavail),
    };
    Some((key, vfs.f_bavail.saturating_mul(block), vfs.f_blocks.saturating_mul(block)))
}

/// The disk `path` is on, its free space and size: the mount point holding
/// it, the longest that's a part of its path.
#[cfg(not(unix))]
fn space(path: &Path) -> Option<(DiskKey, u64, u64)> {
    let path = std::fs::canonicalize(path).ok()?;
    // Windows canonicalizes to a verbatim path (`\\?\C:\...`), whose
    // prefix isn't a mount point's (`C:\`): compared without it.
    let path = match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(plain) if !plain.starts_with("UNC\\") => PathBuf::from(plain),
        _ => path,
    };
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    let disk =
        disks.iter().filter(|d| path.starts_with(d.mount_point())).max_by_key(|d| d.mount_point().as_os_str().len())?;
    Some((disk.mount_point().to_string_lossy().into_owned(), disk.available_space(), disk.total_space()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    #[test]
    fn a_disk_is_low_below_the_size_or_the_share_set_whichever_is_less() {
        let unset = crate::Settings::default().low_disk();
        // As it was before it could be set: 5 GB, or 5 % of a disk under 100 GB.
        assert!(unset.is(5 * GB - 1, 1_000 * GB) && !unset.is(5 * GB, 1_000 * GB));
        assert!(unset.is(2 * GB - 1, 40 * GB) && !unset.is(2 * GB, 40 * GB));
        assert!(!unset.is(0, 0), "a disk of no size said");
        let set = LowDisk { bytes: 100 * GB, percent: 10 };
        assert!(set.is(100 * GB - 1, 4_000 * GB) && !set.is(100 * GB, 4_000 * GB));
        assert!(set.is(50 * GB - 1, 500 * GB) && !set.is(50 * GB, 500 * GB));
        // Of a disk larger than any, not past what a number holds.
        assert!(!LowDisk { bytes: u64::MAX, percent: 50 }.is(u64::MAX / 2, u64::MAX));
    }

    #[test]
    fn a_disk_is_low_no_later_than_downloads_stop_however_little_is_set() {
        let least = LowDisk { bytes: GB, percent: 1 };
        // 1 % of 50 GB is half of the 1 GB where they stop.
        assert!(least.is(GB - 1, 50 * GB) && !least.is(GB, 50 * GB));
        // A tiny disk, of 4 GB: 1 % is 40 MB, and they stop at 200 MB.
        assert!(least.is(GB / 5 - 1, 4 * GB) && !least.is(GB / 5, 4 * GB));
        for total in [0, 1, 19, GB, 4 * GB, 20 * GB, 50 * GB, 8_000 * GB] {
            for free in [0, 1, GB / 5 - 1, GB / 5, GB - 1, GB, total] {
                assert!(!nearly_full(free, total) || least.is(free, total), "{free} of {total}");
            }
        }
        // Where they stop hasn't moved: 1 GB, or 5 % of a disk under 20 GB.
        assert!(nearly_full(GB - 1, 8_000 * GB) && !nearly_full(GB, 8_000 * GB));
        assert!(nearly_full(GB / 5 - 1, 4 * GB) && !nearly_full(GB / 5, 4 * GB));
    }

    #[cfg(unix)]
    #[test]
    fn folders_on_one_filesystem_are_one_disk_though_their_devices_differ() {
        let on = |dev, free| DiskKey { dev, btrfs: None, numbers: (1_000_000, 4096, 0, free) };
        // A union and the disk under it, read while a transcode writes.
        assert!(same_disk(&on(40, 500_000), &on(41, 500_120)));
        // Two disks alike in size, with space unlike.
        assert!(!same_disk(&on(40, 500_000), &on(52, 700_000)));
        // One device, whatever its numbers say.
        assert!(same_disk(&on(40, 1), &on(40, 900_000)));

        let volume = |minor, dev, free| {
            let btrfs = Some(disks::Btrfs { dev: (0, minor), source: format!("/dev/mapper/cachedev_{minor}") });
            DiskKey { btrfs, ..on(dev, free) }
        };
        // Subvolumes of one Btrfs volume, however much is written between.
        assert!(same_disk(&volume(1, 40, 500_000), &volume(1, 41, 300_000)));
        // Two volumes as large and as full as each other, both new.
        assert!(!same_disk(&volume(1, 40, 500_000), &volume(2, 52, 500_000)));
    }

    fn sample(at: i64, cpu: f32, video: u32) -> Sample {
        Sample {
            at,
            measured: Some(Measured {
                cpu_computer: cpu,
                cpu_bosh: cpu / 2.0,
                memory_used: 4_000,
                memory_total: 8_000,
                memory_bosh: 1_000,
            }),
            streams: video,
            video,
            hardware: video.min(1),
            sent_home: 1_000,
            sent_away: 10,
        }
    }

    #[test]
    fn a_minute_averages_its_samples_and_keeps_the_most_at_once() {
        let mut sum = MinuteSum::of(&sample(60_000, 10.0, 0));
        sum.add(&sample(70_000, 30.0, 2));
        sum.add(&sample(80_000, 20.0, 1));
        let row = sum.row();
        assert_eq!(row.minute, 60_000);
        assert!((row.cpu_computer.unwrap() - 20.0).abs() < 1e-9);
        assert!((row.cpu_bosh.unwrap() - 10.0).abs() < 1e-9);
        assert_eq!((row.memory_used, row.memory_total, row.video, row.hardware), (Some(4_000), Some(8_000), 2, 1));
        assert_eq!((row.sent_home, row.sent_away), (Some(3_000), Some(30)), "what was sent is added up");
    }

    #[test]
    fn a_minute_keeps_what_was_sent_though_the_processor_went_unread() {
        let unread = |at| Sample { measured: None, ..sample(at, 0.0, 1) };
        // None read: what was sent and the transcoder's numbers alone.
        let mut sum = MinuteSum::of(&unread(60_000));
        sum.add(&unread(70_000));
        let row = sum.row();
        assert_eq!((row.cpu_computer, row.memory_used, row.memory_total), (None, None, None));
        assert_eq!((row.sent_home, row.sent_away, row.video), (Some(2_000), Some(20), 1));
        // Some read: the averages are of those alone.
        sum.add(&sample(80_000, 30.0, 0));
        let row = sum.row();
        assert!((row.cpu_computer.unwrap() - 30.0).abs() < 1e-9);
        assert_eq!((row.memory_used, row.sent_home), (Some(4_000), Some(3_000)));
    }

    #[test]
    fn hours_count_the_most_plays_at_once_by_how_they_play() {
        let starts = [0, HOUR_MS];
        let span = |started, ended: Option<i64>, method: &str| Span { started, ended, method: method.into() };
        let plays = vec![
            // Going when the first hour started, ends partway.
            span(-10, Some(30 * MINUTE_MS), "direct"),
            span(10 * MINUTE_MS, Some(20 * MINUTE_MS), "transcode"),
            // Starts as the first ends: not three at once.
            span(30 * MINUTE_MS, Some(90 * MINUTE_MS), "remux"),
            // Still playing.
            span(70 * MINUTE_MS, None, "audio"),
        ];
        let dashboard = fold(&starts, 100 * MINUTE_MS, Range::Day, &[], &plays, Some(2));
        assert_eq!(dashboard.buckets[0].plays, ByMethod { direct: 1, streamed: 0, video: 1 });
        assert_eq!(dashboard.buckets[1].plays, ByMethod { direct: 0, streamed: 2, video: 0 });
    }

    #[test]
    fn days_count_the_plays_started_and_minutes_make_averages() {
        let day = 24 * HOUR_MS;
        let starts = [0, day];
        let span = |started, method: &str| Span { started, ended: Some(started + 1), method: method.into() };
        let plays = vec![span(-5, "direct"), span(5, "direct"), span(day + 5, "transcode"), span(day + 6, "remux")];
        let minute = |minute, cpu: f64, video, hardware| Minute {
            minute,
            cpu_computer: Some(cpu),
            cpu_bosh: Some(cpu / 2.0),
            memory_used: Some(10),
            memory_total: Some(20),
            memory_bosh: Some(5),
            streams: video,
            video,
            hardware,
            sent_home: Some(5_000),
            sent_away: Some(500),
        };
        // A minute kept before what was sent was counted.
        let older = Minute { sent_home: None, sent_away: None, ..minute(MINUTE_MS, 10.0, 0, 0) };
        let minutes = [minute(0, 10.0, 0, 0), older, minute(day, 20.0, 2, 2), minute(day + MINUTE_MS, 40.0, 2, 1)];
        let dashboard = fold(&starts, day + HOUR_MS, Range::Week, &minutes, &plays, Some(2));
        assert_eq!(dashboard.buckets[0].plays, ByMethod { direct: 1, streamed: 0, video: 0 });
        assert_eq!(dashboard.buckets[1].plays, ByMethod { direct: 0, streamed: 1, video: 1 });
        assert_eq!(dashboard.buckets[1].cpu_computer, Some(30.0));
        assert_eq!(dashboard.buckets[1].video, 2);
        assert_eq!((dashboard.buckets[0].sent_home, dashboard.buckets[0].sent_away), (Some(5_000), Some(500)));
        assert_eq!((dashboard.buckets[1].sent_home, dashboard.buckets[1].sent_away), (Some(10_000), Some(1_000)));
        let none = fold(&starts, day + HOUR_MS, Range::Week, &[older], &[], None);
        assert_eq!(none.buckets[0].sent_home, None, "no minute counted it");
        // A minute whose processor went unread: what was sent, and no
        // average of nothing.
        let unread = Minute {
            cpu_computer: None,
            cpu_bosh: None,
            memory_used: None,
            memory_total: None,
            memory_bosh: None,
            ..minute(0, 0.0, 0, 0)
        };
        let sent_only = fold(&starts, day + HOUR_MS, Range::Week, &[unread], &[], None);
        assert_eq!((sent_only.buckets[0].sent_home, sent_only.buckets[0].cpu_computer), (Some(5_000), None));
        assert_eq!((dashboard.video_minutes, dashboard.hardware_minutes, dashboard.minutes_at_limit), (4, 3, 2));
    }

    #[test]
    fn hours_start_on_the_zones_hour() {
        let zone = context::Zone::named("Asia/Kolkata").expect("a zone");
        let now = 1_764_000_000_000; // 2025-11-24T16:00:00Z, 21:30 in Kolkata
        let starts = bucket_starts(&zone, now, Range::Day);
        assert_eq!(starts.len(), 24);
        let last = *starts.last().expect("24");
        assert!(last <= now && now - last < HOUR_MS);
        assert_eq!((last + 30 * MINUTE_MS).rem_euclid(HOUR_MS), 0);
    }

    #[test]
    fn folders_on_one_disk_share_its_row() {
        let dir = tempfile::tempdir().expect("a folder");
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::create_dir_all(&a).expect("a");
        std::fs::create_dir_all(&b).expect("b");
        assert!(room(&dir.path().join("missing")).is_none());
        let folders = [(Kept::Data, None, a.clone()), (Kept::Library, Some("Movies".into()), b)];
        let disks = disks(folders.map(|folder| {
            let room = room(&folder.2).expect("its room");
            (folder, room)
        }));
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].holds.len(), 2);
        assert!(disks[0].total >= disks[0].free && disks[0].total > 0);
    }
}
