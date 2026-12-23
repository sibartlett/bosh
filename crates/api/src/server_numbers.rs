//! Activity's numbers, for administrators ([web.md](../../../specs/web.md#activity)):
//! the server now and over the last hour, and the dashboard over 24 hours,
//! 7 or 30 days ([ops.md](../../../specs/ops.md#metrics)). They're the
//! whole machine's, never split by account or person, so every
//! administrator reads the same.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use context::time::rfc3339;
use futures_util::FutureExt;
use futures_util::future::{BoxFuture, Shared};
use playback::machine::{Bucket, Disk, Kept, Room};
use playback::{Machine, Range, Sample};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::AppState;
use crate::error::{ApiError, ErrorCode};
use crate::libraries::admin_watching;

/// The numbers at one moment.
#[derive(Serialize, ToSchema)]
pub(crate) struct SampleView {
    at: String,
    /// The computer's processor: 0 to 100, a share of every core.
    cpu_computer: f32,
    /// Bosh's: the server, its transcoder and the FFmpeg it runs.
    cpu_bosh: f32,
    /// Bytes; in a container, against its limit where one is set.
    memory_used: u64,
    memory_total: u64,
    memory_bosh: u64,
}

impl SampleView {
    /// `s`, where it read the processor and memory.
    fn of(s: &Sample) -> Option<Self> {
        let m = s.measured?;
        Some(Self {
            at: rfc3339(s.at),
            cpu_computer: round1(m.cpu_computer),
            cpu_bosh: round1(m.cpu_bosh),
            memory_used: m.memory_used,
            memory_total: m.memory_total,
            memory_bosh: m.memory_bosh,
        })
    }
}

/// The transcoder now.
#[derive(Serialize, ToSchema)]
pub(crate) struct TranscoderNow {
    /// Whether a transcoder is up.
    up: bool,
    /// Sessions through it, and the most there may be.
    streams: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    streams_limit: Option<u32>,
    /// Of them, converting video, and the most there may be.
    video: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    video_limit: Option<u32>,
    /// Video conversions with the hardware, and on the processor.
    hardware: u32,
    software: u32,
}

/// What Bosh keeps in a folder on a disk.
#[derive(Serialize, ToSchema)]
pub(crate) struct DiskHolds {
    /// `data` (the data folder), `transcoding`, `backups` or `library`.
    what: &'static str,
    /// A library's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    path: String,
}

/// A disk's free space, and what's on it.
#[derive(Serialize, ToSchema)]
pub(crate) struct DiskView {
    free_bytes: u64,
    total_bytes: u64,
    /// Below its threshold: 5 GB, or 5 % of it where that's less.
    low: bool,
    holds: Vec<DiskHolds>,
}

/// How many of the latest samples `now` is taken from (a sample every 10
/// seconds): the newest that read the processor and memory.
const NOW_FROM_THE_LAST: usize = 3;

/// The server now and over the last hour.
#[derive(Serialize, ToSchema)]
pub(crate) struct ServerNumbers {
    /// The latest sample that read the processor and memory, of the last
    /// three; none in the first 20 seconds after start, or where they
    /// can't be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    now: Option<SampleView>,
    /// The last hour, a sample every 10 seconds, oldest first: those that
    /// read the processor and memory.
    hour: Vec<SampleView>,
    transcoder: TranscoderNow,
    /// A row per disk.
    disks: Vec<DiskView>,
}

/// The server's numbers now, and the last hour's, a sample every 10
/// seconds: the computer's and Bosh's processor and memory, the
/// transcoder's streams and video conversions against their limits, and
/// free space, a row per disk naming what Bosh keeps there.
#[utoipa::path(
    get,
    path = "/activity/server",
    operation_id = "get_activity_server",
    tag = "activity",
    responses(
        (status = 200, description = "The numbers", body = ServerNumbers),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 503, description = "The server reads no numbers", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn server(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Err(response) = admin_watching(&state, &headers).await {
        return *response;
    }
    let (Some(machine), Some(playback)) = (state.machine.get(), state.playback.get()) else {
        return unavailable();
    };
    let hour = machine.hour();
    let (streams, video) = playback.conversions_now();
    let limits = playback.conversion_limits();
    let now = machine.now();
    let hardware = now.map_or(0, |s| s.hardware).min(u32::try_from(video).unwrap_or(u32::MAX));
    let video = u32::try_from(video).unwrap_or(u32::MAX);
    let transcoder = TranscoderNow {
        up: playback.transcoder().is_some(),
        streams: u32::try_from(streams).unwrap_or(u32::MAX),
        streams_limit: limits.map(|(s, _)| u32::try_from(s).unwrap_or(u32::MAX)),
        video,
        video_limit: limits.map(|(_, v)| u32::try_from(v).unwrap_or(u32::MAX)),
        hardware,
        software: video.saturating_sub(hardware),
    };
    let folders = folders(&state, machine).await;
    let (disks, _) = state.disk_looks.disks(folders, state.context.now_ms()).await;
    Json(ServerNumbers {
        // The latest of the last few that read them: one read that failed
        // leaves the panel as it was, but an old reading isn't now.
        now: hour.iter().rev().take(NOW_FROM_THE_LAST).find_map(SampleView::of),
        hour: hour.iter().filter_map(SampleView::of).collect(),
        transcoder,
        disks: disks.iter().map(disk_view).collect(),
    })
    .into_response()
}

/// How long anything waits for the disks: a share that stopped answering
/// can hold a look at it for hours, and everything else goes on.
const DISKS_WITHIN: Duration = Duration::from_secs(5);
/// What a look that began longer ago than this found is too old to tell.
const DISKS_FRESH: i64 = 2 * 60 * 1000;

/// What Bosh keeps in a folder, a library's by its name.
type Folder = (Kept, Option<String>, PathBuf);

/// A look at the disk a folder is on, and when it began.
#[derive(Clone)]
struct Look {
    began: i64,
    room: Shared<BoxFuture<'static, Option<Room>>>,
}

/// The looks at disks under way, by folder, shared by all who ask: a share
/// that hangs holds one thread, however often it's asked after.
#[derive(Default)]
pub(crate) struct DiskLooks(Mutex<HashMap<PathBuf, Look>>);

impl DiskLooks {
    /// The disks `folders` are on that answer in time, and whether all of
    /// them did. Each folder is looked at apart, so a share that hangs
    /// keeps only its own disk's figures.
    pub(crate) async fn disks(&self, folders: Vec<Folder>, now: i64) -> (Vec<Disk>, bool) {
        let looks: Vec<Look> = {
            let mut looks = self.looks();
            looks.retain(|path, _| folders.iter().any(|(_, _, folder)| folder == path));
            let of = |path: &PathBuf| looks.entry(path.clone()).or_insert_with(|| look(path, now)).clone();
            folders.iter().map(|(_, _, path)| path).map(of).collect()
        };
        let looked = looks.into_iter().zip(folders).map(async |(look, folder)| {
            let room = tokio::time::timeout(DISKS_WITHIN, look.room.clone()).await.ok()?;
            // Done: the next to ask looks again.
            let mut looks = self.looks();
            if looks.get(&folder.2).is_some_and(|kept| kept.room.ptr_eq(&look.room)) {
                looks.remove(&folder.2);
            }
            (now - look.began <= DISKS_FRESH).then_some((folder, room))
        });
        let looked = futures_util::future::join_all(looked).await;
        let all = looked.iter().all(Option::is_some);
        let found = looked.into_iter().flatten().filter_map(|(folder, room)| Some((folder, room?)));
        (playback::machine::disks(found), all)
    }

    fn looks(&self) -> MutexGuard<'_, HashMap<PathBuf, Look>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Starts looking at the disk `path` is on, off the async threads.
fn look(path: &Path, now: i64) -> Look {
    let path = path.to_owned();
    let look = tokio::task::spawn_blocking(move || playback::machine::room(&path));
    Look { began: now, room: look.map(|room| room.ok().flatten()).boxed().shared() }
}

/// The folders Bosh keeps things in: the data folder, transcoding and
/// backups in it (or in the folder chosen for them), and the libraries'
/// folders on this computer.
pub(crate) async fn folders(state: &AppState, machine: &Machine) -> Vec<Folder> {
    let data = machine.data_folder().to_path_buf();
    let backups = match state.backups.get() {
        Some(backups) => backups.folder().await.ok(),
        None => None,
    };
    let mut folders = vec![
        (Kept::Data, None, data.clone()),
        (Kept::Transcoding, None, data.join("transcode")),
        (Kept::Backups, None, backups.unwrap_or_else(|| data.join(::backups::FOLDER))),
    ];
    let local: Vec<uuid::Uuid> = match state.connections.store().list().await {
        Ok(list) => list.into_iter().filter(|c| c.integration == "local").map(|c| c.id).collect(),
        Err(err) => {
            tracing::warn!("the connections can't be read for free space: {err}");
            Vec::new()
        }
    };
    let libraries = state.catalog.libraries().await.unwrap_or_default();
    for library in libraries {
        let Ok(Some(detail)) = state.catalog.library(library.id).await else { continue };
        for location in detail.locations.iter().filter(|l| local.contains(&l.connection)) {
            folders.push((Kept::Library, Some(library.name.clone()), PathBuf::from(&location.root)));
        }
    }
    folders
}

fn disk_view(disk: &Disk) -> DiskView {
    DiskView {
        free_bytes: disk.free,
        total_bytes: disk.total,
        low: playback::machine::low(disk.free, disk.total),
        holds: disk
            .holds
            .iter()
            .map(|(kept, name, path)| DiskHolds {
                what: match kept {
                    Kept::Data => "data",
                    Kept::Transcoding => "transcoding",
                    Kept::Backups => "backups",
                    Kept::Library => "library",
                },
                name: name.clone(),
                path: path.display().to_string(),
            })
            .collect(),
    }
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DashboardQuery {
    /// `24h` (by hour, the default), `7d` or `30d` (by day).
    range: Option<String>,
}

/// Plays in a bucket, by how they play: for hours, the most at once; for
/// days, the plays started.
#[derive(Serialize, ToSchema)]
pub(crate) struct ByMethodView {
    /// As it is.
    direct: u32,
    /// Copied into a stream, or with its audio converted.
    streamed: u32,
    /// Video converted.
    video: u32,
}

/// An hour or a day of the dashboard.
#[derive(Serialize, ToSchema)]
pub(crate) struct BucketView {
    /// Its start.
    start: String,
    plays: ByMethodView,
    /// Video conversions at once, at most.
    video_conversions: u32,
    /// The processor, on average, 0 to 100; none without samples.
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_computer: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_bosh: Option<f64>,
    /// Memory, on average, in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_used: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_total: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    memory_bosh: Option<i64>,
    /// Bytes Bosh sent its clients in it, at home and away from home; none
    /// before they were counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    sent_home: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sent_away: Option<i64>,
}

impl From<&Bucket> for BucketView {
    fn from(b: &Bucket) -> Self {
        Self {
            start: rfc3339(b.start),
            plays: ByMethodView { direct: b.plays.direct, streamed: b.plays.streamed, video: b.plays.video },
            video_conversions: b.video,
            cpu_computer: b.cpu_computer.map(round1f),
            cpu_bosh: b.cpu_bosh.map(round1f),
            memory_used: b.memory_used,
            memory_total: b.memory_total,
            memory_bosh: b.memory_bosh,
            sent_home: b.sent_home,
            sent_away: b.sent_away,
        }
    }
}

/// The dashboard's series over a range.
#[derive(Serialize, ToSchema)]
pub(crate) struct DashboardView {
    /// `24h`, `7d` or `30d`.
    range: &'static str,
    /// Oldest first; the last is this hour, or today.
    buckets: Vec<BucketView>,
    /// The limit of video conversions now.
    #[serde(skip_serializing_if = "Option::is_none")]
    video_limit: Option<u32>,
    /// Of the video conversions over the range, the share the hardware
    /// made, 0 to 1; none without conversions.
    #[serde(skip_serializing_if = "Option::is_none")]
    hardware_share: Option<f64>,
    /// Minutes at the limit of video conversions, as it is now.
    minutes_at_limit: i64,
    /// The server's time zone (an IANA name): the buckets' hours and days
    /// are its, so they're labeled by it.
    time_zone: String,
}

/// The dashboard over the last 24 hours (by hour) or 7 or 30 days (by day),
/// in the server's time zone: sessions by how they play (for hours, the
/// most at once; for days, the plays started), the video conversions at
/// once against the limit and the share the hardware made, what Bosh sent
/// at home and away, and the processor and memory, the computer's and
/// Bosh's. Everyone's: the numbers are the whole server's.
#[utoipa::path(
    get,
    path = "/activity/dashboard",
    operation_id = "get_activity_dashboard",
    tag = "activity",
    params(DashboardQuery),
    responses(
        (status = 200, description = "The series", body = DashboardView),
        (status = 401, description = "Not signed in", body = ApiError),
        (status = 403, description = "Not an administrator, or administration needs confirming", body = ApiError),
        (status = 422, description = "`range` isn't one of them", body = ApiError),
        (status = 503, description = "The server reads no numbers", body = ApiError),
    ),
    extensions(("x-access" = json!("admin_session"))),
)]
pub(crate) async fn dashboard(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<DashboardQuery>, QueryRejection>,
) -> Response {
    if let Err(response) = admin_watching(&state, &headers).await {
        return *response;
    }
    let code = query.ok().and_then(|Query(q)| q.range).unwrap_or_else(|| "24h".into());
    let Some(range) = Range::of(&code) else {
        return ApiError::invalid("range", "activity.notARange").into_response();
    };
    let Some(machine) = state.machine.get() else { return unavailable() };
    let dashboard = match machine.dashboard(range).await {
        Ok(dashboard) => dashboard,
        Err(err) => {
            tracing::error!("the dashboard's numbers can't be read: {err}");
            return ApiError::new(ErrorCode::Internal, "activity.unreadable").into_response();
        }
    };
    let hardware_share = (dashboard.video_minutes > 0)
        .then(|| round2(dashboard.hardware_minutes as f64 / dashboard.video_minutes as f64));
    Json(DashboardView {
        range: match range {
            Range::Day => "24h",
            Range::Week => "7d",
            Range::Month => "30d",
        },
        buckets: dashboard.buckets.iter().map(BucketView::from).collect(),
        video_limit: dashboard.video_limit,
        hardware_share,
        minutes_at_limit: dashboard.minutes_at_limit,
        time_zone: dashboard.time_zone.clone(),
    })
    .into_response()
}

fn unavailable() -> Response {
    ApiError::new(ErrorCode::Unavailable, "activity.noNumbers").into_response()
}

fn round1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

fn round1f(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_share_that_hangs_hides_no_other_disks_room() {
        let here = std::env::temp_dir();
        let share = PathBuf::from("/share");
        let folders = || vec![(Kept::Data, None, here.clone()), (Kept::Library, None, share.clone())];
        let looks = DiskLooks::default();
        let hung = Look { began: 0, room: std::future::pending().boxed().shared() };
        looks.looks().insert(share.clone(), hung.clone());

        for _ in 0..2 {
            let (disks, all) = looks.disks(folders(), 0).await;
            assert_eq!(disks.iter().map(|d| d.holds.len()).collect::<Vec<_>>(), [1], "the data folder's alone");
            assert!(!all, "the share hasn't answered");
            assert!(looks.looks()[&share].room.ptr_eq(&hung.room), "still the one look");
            assert_eq!(looks.looks().len(), 1, "the other is done");
        }

        // What the share said hours ago is no news; it's looked at again.
        let late = std::future::ready(playback::machine::room(&here)).boxed().shared();
        looks.looks().insert(share.clone(), Look { began: 0, room: late });
        let (disks, all) = looks.disks(folders(), DISKS_FRESH * 9).await;
        assert_eq!((disks[0].holds.len(), all), (1, false));
        assert!(looks.looks().is_empty());
    }
}
