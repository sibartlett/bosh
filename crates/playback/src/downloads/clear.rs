//! Clearing up converted downloads (playback.md#converted-downloads,
//! ops.md#clean-up): what `conversions/` holds, and for how long.
//!
//! - **The grace period**: a file nobody has collected goes
//!   [`GRACE_MS`] after it's ready, its downloads `waiting` for their
//!   device, which has it made again when it next checks in. A collection
//!   that stalled as long is the same: its download `waiting`, its file
//!   gone unless another download holds it.
//! - **Kept files**: a ready file no download needs any more (each on its
//!   device or ended) is kept, for another download of the same to take
//!   without a second conversion, for [`KEPT_MS`] at most; sooner where
//!   the budget or the disk needs the room, or once its copy is gone.
//! - **The budget**: `conversions/` holds at most what Settings → Playback
//!   says (50 GB unless set). A conversion that would go past it first
//!   lets kept files go, oldest kept first, then evicts the oldest file no
//!   device is collecting, its downloads `waiting` as above; one that
//!   can't fit even then waits.
//! - **Disk space**: with the data folder's disk low, as Settings →
//!   Playback has it, kept files go, oldest kept first, then new
//!   conversions wait; with it nearly full, one under way stops
//!   (ops.md#disk-space).
//! - **Ended records**: a download `failed` is removed [`ENDED_KEPT_MS`]
//!   after it ended. One on a device stays as long as the device is known:
//!   a device unseen for a year with nothing waiting for it is forgotten,
//!   with what it held (one with no downloads, its own name and choices,
//!   after 30 days); one removed, its downloads still to be told to go,
//!   as long.
//!
//! A file being fetched (a chunk asked for in the last [`FETCHING_MS`]) is
//! never evicted by either.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use db::DbError;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use super::devices::{self, FORGET_DEVICE_MS};
use super::{Downloads, KEY_LASTS_MS};
use crate::machine::{self, LowDisk};

/// The job that clears up `conversions/` and ended downloads.
pub const CLEAR_UP: &str = "playback.downloads_clear_up";
/// How often it runs.
const CLEAR_UP_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long a file nobody has collected is kept after it's ready.
pub const GRACE_MS: i64 = 7 * super::DAY_MS;
/// How long a file no download needs any more is kept at most.
pub const KEPT_MS: i64 = 30 * super::DAY_MS;
/// How long a download that failed is listed.
pub const ENDED_KEPT_MS: i64 = 30 * super::DAY_MS;
/// A collection is under way while its device asked for a chunk this
/// recently: as long as a key lasts.
const FETCHING_MS: i64 = KEY_LASTS_MS;

/// What a clear-up did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cleared {
    /// Files gone after the grace period, kept long enough, their copy
    /// gone, or to keep to the budget or for disk space.
    pub files: usize,
    /// Ended downloads removed.
    pub ended: usize,
    /// Collections that stalled, to be made again.
    pub stalled: usize,
    /// Devices forgotten: unseen for a year, or for 30 days with no
    /// downloads.
    pub devices: usize,
}

/// Room on the data folder's disk for converted downloads.
/// Least room first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Room {
    /// Nearly full: conversions under way stop.
    NearlyFull,
    /// Low: new conversions wait.
    Low,
    Enough,
}

impl Downloads {
    /// Clears up: collections stalled past the grace period, files past
    /// it, kept files past [`KEPT_MS`] or whose copy is gone,
    /// `conversions/` kept to its budget (lowered since the last
    /// conversion), kept files while the disk is low, devices long unseen,
    /// failed downloads past [`ENDED_KEPT_MS`], rows no download needs
    /// (kept, where they're made), and files in `conversions/` no row
    /// names.
    pub async fn clear_up(&self) -> Result<Cleared, DbError> {
        let now = self.now();
        let stalled = self.stalled(now).await?;
        // A file's age is its newest ready download's: one that joined it
        // since has its own seven days.
        let stale: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM download_files f WHERE state = 'ready' AND kept IS NULL
                 AND IFNULL((SELECT MAX(d.ready) FROM downloads d WHERE d.file_id = f.id
                                 AND d.state IN ('ready', 'collecting')), f.ready) < ?1"#,
            now.saturating_sub(GRACE_MS)
        )
        .fetch_all(self.db().read())
        .await?;
        let mut files = 0;
        for file in stale {
            files += usize::from(self.evict(file).await?.is_some());
        }
        // Kept long enough, its copy gone (and with it the copy's parts),
        // or its copy's file changed since: another download can't take it.
        let done_with: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM download_files f WHERE kept IS NOT NULL
                 AND (kept < ?1 OR source IS NULL OR source IS NOT (
                     SELECT hex(p.file_id) || ':' || s.size || ':' || IFNULL(s.modified, '')
                     FROM copy_parts p JOIN files s ON s.id = p.file_id
                     WHERE p.copy_id = f.copy_id ORDER BY p.position LIMIT 1))"#,
            now.saturating_sub(KEPT_MS)
        )
        .fetch_all(self.db().read())
        .await?;
        for file in done_with {
            files += usize::from(self.discard(file).await?.is_some());
        }
        files += self.make_room(0).await?.1;
        files += self.room_for(0, Room::Enough).await?.1;
        let mut tx = self.db().write().await?;
        let forgetting = self.forgetting(None).await;
        let (devices, forgotten) = devices::forget_devices(&mut tx, None, &forgetting, now).await?;
        // A removed device's downloads, still to be told to go, go once it
        // has been away as long as an unseen device is kept.
        let canceled = sqlx::query!(
            r#"DELETE FROM downloads WHERE remove = 1 AND IFNULL(ended, asked) < ?1 AND NOT EXISTS (
                   SELECT 1 FROM account_devices v WHERE v.account_id = downloads.account_id
                       AND v.id = downloads.device_id)
               RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid""#,
            now.saturating_sub(FORGET_DEVICE_MS)
        )
        .fetch_all(&mut *tx)
        .await?;
        let pruned = sqlx::query!(
            r#"DELETE FROM downloads WHERE state = 'failed' AND ended < ?1
               RETURNING file_id AS "file?: Uuid""#,
            now.saturating_sub(ENDED_KEPT_MS)
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        drop(forgetting);
        self.tell(canceled.into_iter().map(|r| (r.profile, r.id)).chain(forgotten));
        // Rows no download needs any more: those pruned, those of devices
        // forgotten, and any a failure left. Those made are kept.
        let unneeded: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT f.id AS "id!: Uuid" FROM download_files f WHERE f.kept IS NULL AND NOT EXISTS (
                   SELECT 1 FROM downloads d WHERE d.file_id = f.id
                       AND d.holds)"#
        )
        .fetch_all(self.db().read())
        .await?;
        for file in unneeded {
            self.release(file).await?;
        }
        self.remove_strays().await?;
        let ended = pruned.len();
        if files > 0 || ended > 0 || stalled > 0 || devices > 0 {
            tracing::info!(files, ended, stalled, devices, "converted downloads were cleared up");
        }
        Ok(Cleared { files, ended, stalled, devices })
    }

    /// Collections whose device has fetched nothing for the grace period:
    /// each `waiting`, made again when its device next checks in, its file
    /// let go unless another download holds it. How many.
    async fn stalled(&self, now: i64) -> Result<usize, DbError> {
        let mut tx = self.db().write().await?;
        let moved = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", profile_id AS "profile!: Uuid", file_id AS "file?: Uuid" FROM downloads
               WHERE state = 'collecting' AND remove = 0 AND IFNULL(fetched, ready) < ?1"#,
            now.saturating_sub(GRACE_MS)
        )
        .fetch_all(&mut *tx)
        .await?;
        for download in &moved {
            super::waiting_again(&mut tx, download.id).await?;
        }
        tx.commit().await?;
        let files: HashSet<Uuid> = moved.iter().filter_map(|d| d.file).collect();
        let stalled = moved.len();
        self.tell(moved.into_iter().map(|r| (r.profile, r.id)));
        // Its file goes as one nobody collected does: not kept.
        for file in files {
            self.discard(file).await?;
        }
        Ok(stalled)
    }

    /// Lets a `ready` file go before its devices collected it, unless one
    /// is fetching it: its downloads become `waiting`, made again when
    /// their device next checks in. The bytes it freed, if it went.
    pub(super) async fn evict(&self, file: Uuid) -> Result<Option<u64>, DbError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let evictable = sqlx::query_scalar!(
            r#"SELECT 1 AS "x!: i64" FROM download_files f WHERE id = ?1 AND state = 'ready'
                 AND NOT EXISTS (SELECT 1 FROM downloads d WHERE d.file_id = f.id AND (d.reader_device IS NOT NULL OR
                     (d.state = 'collecting' AND d.fetched >= ?2)))"#,
            file,
            now.saturating_sub(FETCHING_MS)
        )
        .fetch_optional(&mut *tx)
        .await?;
        if evictable.is_none() {
            return Ok(None);
        }
        let moved = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", profile_id AS "profile!: Uuid" FROM downloads
               WHERE file_id = ?1 AND state IN ('ready', 'collecting')"#,
            file
        )
        .fetch_all(&mut *tx)
        .await?;
        for download in &moved {
            super::waiting_again(&mut tx, download.id).await?;
        }
        tx.commit().await?;
        self.tell(moved.into_iter().map(|r| (r.profile, r.id)));
        // Another download may have taken it meanwhile: then it stays.
        self.discard(file).await
    }

    /// What `conversions/` holds now against its budget: the bytes of its
    /// ready files, kept ones included (Settings → Playback says it beside
    /// the budget).
    pub async fn held_bytes(&self) -> Result<u64, DbError> {
        let held = sqlx::query_scalar!(
            r#"SELECT IFNULL(SUM(bytes), 0) AS "bytes!: i64" FROM download_files WHERE state = 'ready'"#
        )
        .fetch_one(self.db().read())
        .await?;
        Ok(u64::try_from(held).unwrap_or(0))
    }

    /// Makes room in the budget for a file of about `bytes`, letting kept
    /// files go first, oldest kept first, then evicting the oldest ready
    /// files no device is fetching, the oldest by their newest ready
    /// download: whether it fits, and how many files went. None goes unless
    /// that's room enough. A file bigger than the whole budget fits once
    /// `conversions/` holds nothing else.
    pub(super) async fn make_room(&self, bytes: u64) -> Result<(bool, usize), DbError> {
        let budget = self.inner.playback.settings().conversions_budget();
        let fits = |held: u64| held == 0 || held.saturating_add(bytes) <= budget;
        if fits(self.held_bytes().await?) {
            return Ok((true, 0));
        }
        let files = sqlx::query!(
            r#"SELECT f.id AS "id!: Uuid", IFNULL(f.bytes, 0) AS "bytes!: i64", f.kept IS NOT NULL AS "kept!: bool",
                      EXISTS (SELECT 1 FROM downloads d WHERE d.file_id = f.id AND (d.reader_device IS NOT NULL OR
                          (d.state = 'collecting' AND d.fetched >= ?1))) AS "fetching!: bool"
               FROM download_files f WHERE f.state = 'ready'
               ORDER BY f.kept IS NULL, f.kept, IFNULL((SELECT MAX(d.ready) FROM downloads d WHERE d.file_id = f.id
                                    AND d.state IN ('ready', 'collecting')), f.ready), f.id"#,
            self.now().saturating_sub(FETCHING_MS)
        )
        .fetch_all(self.db().read())
        .await?;
        let size = |b: i64| u64::try_from(b).unwrap_or(0);
        let mut held: u64 = files.iter().map(|f| size(f.bytes)).sum();
        if fits(held) {
            return Ok((true, 0));
        }
        let kept: u64 = files.iter().filter(|f| f.fetching).map(|f| size(f.bytes)).sum();
        if !fits(kept) {
            return Ok((false, 0));
        }
        let mut went = 0;
        for file in files.iter().filter(|f| !f.fetching) {
            // A kept file a download took meanwhile is needed again, and
            // stays: `discard` lets go only what nothing needs.
            let freed = if file.kept { self.discard(file.id).await? } else { self.evict(file.id).await? };
            if let Some(freed) = freed {
                went += 1;
                held = held.saturating_sub(freed);
                if fits(held) {
                    return Ok((true, went));
                }
            }
        }
        Ok((false, went))
    }

    /// Whether the data folder's disk has at least `wanted` room once
    /// `adding` more bytes are written there, letting kept files go, oldest
    /// kept first, until it does; and how many went. None goes unless
    /// letting them all go would be room enough. The disk is measured once:
    /// some file systems free what's removed only later.
    pub(super) async fn room_for(&self, adding: u64, wanted: Room) -> Result<(bool, usize), DbError> {
        let (space, low) = (self.space().await, self.inner.playback.settings().low_disk());
        let room = |freeing| room_of(space, adding, freeing, low);
        if room(0) >= wanted {
            return Ok((true, 0));
        }
        let kept = sqlx::query!(
            r#"SELECT id AS "id!: Uuid", IFNULL(bytes, 0) AS "bytes!: i64" FROM download_files
               WHERE kept IS NOT NULL ORDER BY kept, id"#
        )
        .fetch_all(self.db().read())
        .await?;
        let all: u64 = kept.iter().map(|k| u64::try_from(k.bytes).unwrap_or(0)).sum();
        if room(all) < wanted {
            return Ok((false, 0));
        }
        let (mut freed, mut left, mut went) = (0u64, all, 0);
        for file in kept {
            left = left.saturating_sub(u64::try_from(file.bytes).unwrap_or(0));
            if let Some(bytes) = self.discard(file.id).await? {
                went += 1;
                freed = freed.saturating_add(bytes);
                if room(freed) >= wanted {
                    return Ok((true, went));
                }
            } else if self.file_held(file.id).await? {
                // A download took it meanwhile: unless the rest are still
                // enough, none more goes.
                if room(freed.saturating_add(left)) < wanted {
                    break;
                }
            } else {
                // Gone already, by another way: freed all the same.
                freed = freed.saturating_add(u64::try_from(file.bytes).unwrap_or(0));
                if room(freed) >= wanted {
                    return Ok((true, went));
                }
            }
        }
        Ok((false, went))
    }

    /// Whether `file`'s row is still there.
    async fn file_held(&self, file: Uuid) -> Result<bool, DbError> {
        Ok(sqlx::query_scalar!(r#"SELECT 1 AS "x!: i64" FROM download_files WHERE id = ?1"#, file)
            .fetch_optional(self.db().read())
            .await?
            .is_some())
    }

    /// Room on the data folder's disk, where `conversions/` is, once
    /// `adding` more bytes are written there and `freeing` removed: enough
    /// where it can't be read.
    pub(super) async fn room_after(&self, adding: u64, freeing: u64) -> Room {
        room_of(self.space().await, adding, freeing, self.inner.playback.settings().low_disk())
    }

    /// The free space and size of the disk `conversions/` is on, or the
    /// data folder before its first file; `None` where it can't be read.
    async fn space(&self) -> Option<(u64, u64)> {
        let folder = self.inner.folder.clone();
        let measure = self.disk_space();
        tokio::task::spawn_blocking(move || {
            let path = folder.ancestors().find(|p| p.exists())?;
            measure(path)
        })
        .await
        .ok()
        .flatten()
    }

    /// Files in `conversions/` no row names: left by a crash, or by a row
    /// gone while its file couldn't be removed.
    async fn remove_strays(&self) -> Result<(), DbError> {
        let Ok(mut entries) = tokio::fs::read_dir(&self.inner.folder).await else { return Ok(()) };
        let known: HashSet<Uuid> = sqlx::query_scalar!(r#"SELECT id AS "id!: Uuid" FROM download_files"#)
            .fetch_all(self.db().read())
            .await?
            .into_iter()
            .collect();
        while let Ok(Some(entry)) = entries.next_entry().await {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // `{id}.mp4`, `{id}.{track}.vtt`; a `.part` is a take under way.
            if name.ends_with(".part") {
                continue;
            }
            let Some(id) = name.split('.').next().and_then(|id| Uuid::try_parse(id).ok()) else { continue };
            if known.contains(&id) {
                continue;
            }
            if let Err(err) = tokio::fs::remove_file(entry.path()).await {
                tracing::warn!(file = %id, "a converted download's stray file can't be removed: {err}");
            }
        }
        Ok(())
    }

    /// The clear-up's hourly schedule.
    pub fn clear_up_schedule() -> Schedule {
        Schedule {
            name: CLEAR_UP.into(),
            every: CLEAR_UP_EVERY,
            kind: CLEAR_UP,
            subject: String::new(),
            class: Class::Upkeep,
            check: true,
        }
    }

    /// The clear-up's handler.
    pub fn clear_up_handler(&self) -> Arc<dyn Handler> {
        Arc::new(ClearUp(self.clone()))
    }
}

/// What a clear-up did, for History: only what it did.
fn summary(cleared: Cleared) -> String {
    let count = |n: usize, one: &str, many: &str| (n > 0).then(|| jobs::counted(n as u64, one, many));
    let parts: Vec<String> = [
        count(cleared.files, "converted file removed", "converted files removed"),
        count(cleared.ended, "ended download removed", "ended downloads removed"),
        count(cleared.stalled, "stalled download to be made again", "stalled downloads to be made again"),
        count(cleared.devices, "unseen device forgotten", "unseen devices forgotten"),
    ]
    .into_iter()
    .flatten()
    .collect();
    parts.join(", ")
}

/// The room a disk with `space` (free, total) has once `adding` more
/// bytes are written and `freeing` removed, `low` as it's set: enough where
/// it can't be read.
fn room_of(space: Option<(u64, u64)>, adding: u64, freeing: u64, low: LowDisk) -> Room {
    match space.map(|(free, total)| (free.saturating_add(freeing).saturating_sub(adding), total)) {
        Some((free, total)) if machine::nearly_full(free, total) => Room::NearlyFull,
        Some((free, total)) if low.is(free, total) => Room::Low,
        _ => Room::Enough,
    }
}

/// About how big a converted file of `duration_ms` at `video_kbps` is, in
/// bytes: its video and audio at their bitrates.
pub(super) fn estimate(video_kbps: u32, duration_ms: Option<i64>) -> u64 {
    let ms = u64::try_from(duration_ms.unwrap_or(0)).unwrap_or(0);
    // kbit/s × ms = bits; ÷ 8 for bytes.
    (u64::from(video_kbps) + u64::from(super::audio_kbps())).saturating_mul(ms) / 8
}

struct ClearUp(Downloads);

impl Handler for ClearUp {
    fn kind(&self) -> &'static str {
        CLEAR_UP
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let cleared = self.0.clear_up().await.map_err(|err| JobError::retry(err.to_string()))?;
            let done = cleared.files + cleared.ended + cleared.stalled + cleared.devices;
            if done == 0 {
                job.nothing_to_do();
            } else {
                job.done(u64::try_from(done).unwrap_or(u64::MAX));
                job.summary(summary(cleared));
            }
            Ok(Done::Finished)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_ups_summary_says_only_what_it_did() {
        assert_eq!(summary(Cleared { files: 1, ..Cleared::default() }), "1 converted file removed");
        assert_eq!(
            summary(Cleared { ended: 2, stalled: 1, devices: 3, ..Cleared::default() }),
            "2 ended downloads removed, 1 stalled download to be made again, 3 unseen devices forgotten"
        );
        assert_eq!(summary(Cleared { ended: 1234, ..Cleared::default() }), "1,234 ended downloads removed");
    }

    #[test]
    fn a_files_size_is_guessed_from_its_bitrates() {
        // Ten minutes at 720p's 4,000 kbit/s and the audio's 192.
        assert_eq!(estimate(4000, Some(600_000)), 314_400_000);
        assert_eq!(estimate(4000, None), 0, "unknown: only what's held already counts");
        assert_eq!(estimate(4000, Some(-5)), 0);
    }
}
