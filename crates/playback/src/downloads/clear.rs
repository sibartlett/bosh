//! Clearing up converted downloads (playback.md#converted-downloads,
//! ops.md#clean-up): what `conversions/` holds, and for how long.
//!
//! - **The grace period**: a file nobody has collected goes
//!   [`GRACE_MS`] after it's ready, its downloads `waiting` for their
//!   device, which has it made again when it next checks in.
//! - **The budget**: `conversions/` holds at most what Settings → Playback
//!   says (50 GB unless set). A conversion that would go past it first
//!   evicts the oldest file no device is collecting, its downloads
//!   `waiting` as above; one that can't fit even then waits.
//! - **Disk space**: below the data folder's first threshold, new
//!   conversions wait; below the second, one under way stops
//!   (ops.md#disk-space).
//! - **Ended records**: a download `expired` or `failed` is removed
//!   [`ENDED_KEPT_MS`] after it ended.
//!
//! A file being fetched (a chunk asked for in the last [`FETCHING_MS`]) is
//! never evicted by either.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use db::DbError;
use jobs::{BoxFuture, Class, Done, Handler, JobCx, JobError, Schedule};
use uuid::Uuid;

use super::{Downloads, KEY_LASTS_MS, parse_tracks};
use crate::machine;

/// The job that clears up `conversions/` and ended downloads.
pub const CLEAR_UP: &str = "playback.downloads_clear_up";
/// How often it runs.
pub const CLEAR_UP_EVERY: Duration = Duration::from_secs(60 * 60);
/// How long a file nobody has collected is kept after it's ready.
pub const GRACE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// How long a download that ended (`expired` or `failed`) is listed.
pub const ENDED_KEPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// A collection is under way while its device asked for a chunk this
/// recently: as long as a key lasts.
pub const FETCHING_MS: i64 = KEY_LASTS_MS;
/// The audio a converted file carries, in kbit/s: stereo AAC's.
const AUDIO_KBPS: u64 = 192;

/// What a clear-up did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cleared {
    /// Files gone after the grace period.
    pub files: usize,
    /// Ended downloads removed.
    pub ended: usize,
}

/// Room on the data folder's disk for converted downloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Room {
    Enough,
    /// Below the first threshold: new conversions wait.
    Low,
    /// Below the second: conversions under way stop.
    NearlyFull,
}

impl Downloads {
    /// Clears up: files past the grace period, ended downloads past
    /// [`ENDED_KEPT_MS`], rows no download needs, and files in
    /// `conversions/` no row names.
    pub async fn clear_up(&self) -> Result<Cleared, DbError> {
        let now = self.now();
        let stale: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM download_files WHERE state = 'ready' AND ready < ?1 ORDER BY ready"#,
            now.saturating_sub(GRACE_MS)
        )
        .fetch_all(self.db().read())
        .await?;
        let mut files = 0;
        for file in stale {
            if self.evict(file).await? {
                files += 1;
            }
        }
        let mut tx = self.db().write().await?;
        let pruned = sqlx::query!(
            r#"DELETE FROM downloads WHERE state IN ('expired', 'failed') AND ended < ?1
               RETURNING file_id AS "file?: Uuid""#,
            now.saturating_sub(ENDED_KEPT_MS)
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        // Rows no download needs any more: those pruned, and any a failure
        // left.
        let unneeded: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT f.id AS "id!: Uuid" FROM download_files f WHERE NOT EXISTS (
                   SELECT 1 FROM downloads d WHERE d.file_id = f.id
                       AND d.state IN ('queued', 'converting', 'ready', 'collecting', 'waiting'))"#
        )
        .fetch_all(self.db().read())
        .await?;
        for file in unneeded {
            self.release(file).await?;
        }
        self.remove_strays().await?;
        let ended = pruned.len();
        if files > 0 || ended > 0 {
            tracing::info!(files, ended, "converted downloads were cleared up");
        }
        Ok(Cleared { files, ended })
    }

    /// Lets a `ready` file go before its devices collected it, unless one
    /// is fetching it: its downloads become `waiting`, made again when
    /// their device next checks in. Whether it went.
    pub(super) async fn evict(&self, file: Uuid) -> Result<bool, DbError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let fetching = sqlx::query_scalar!(
            r#"SELECT 1 AS "x!: i64" FROM downloads WHERE file_id = ?1 AND state = 'collecting' AND fetched >= ?2
               LIMIT 1"#,
            file,
            now.saturating_sub(FETCHING_MS)
        )
        .fetch_optional(&mut *tx)
        .await?;
        if fetching.is_some() {
            return Ok(false);
        }
        let moved = sqlx::query!(
            r#"UPDATE downloads SET state = 'waiting', file_id = NULL, ready = NULL, fetched = NULL, fetched_to = 0
               WHERE file_id = ?1 AND state IN ('ready', 'collecting')
               RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid""#,
            file
        )
        .fetch_all(&mut *tx)
        .await?;
        for download in &moved {
            super::forget_keys(&mut tx, download.id).await?;
        }
        let gone = sqlx::query_scalar!(
            "DELETE FROM download_files WHERE id = ?1 AND state = 'ready' RETURNING subtitles",
            file
        )
        .fetch_optional(&mut *tx)
        .await?;
        let Some(subtitles) = gone else { return Ok(false) };
        tx.commit().await?;
        self.remove_files(file, &parse_tracks(&subtitles)).await;
        self.tell(moved.into_iter().map(|r| (r.profile, r.id)));
        Ok(true)
    }

    /// Makes room in the budget for a file of about `bytes`, evicting the
    /// oldest ready files no device is fetching: whether it fits. A file
    /// bigger than the whole budget fits once `conversions/` holds nothing
    /// else.
    pub(super) async fn make_room(&self, bytes: u64) -> Result<bool, DbError> {
        let budget = self.inner.playback.settings().conversions_budget();
        let mut held = self.held_bytes().await?;
        if held.saturating_add(bytes) <= budget || held == 0 {
            return Ok(true);
        }
        let oldest: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM download_files WHERE state = 'ready' ORDER BY ready, id"#
        )
        .fetch_all(self.db().read())
        .await?;
        for file in oldest {
            if self.evict(file).await? {
                held = self.held_bytes().await?;
                if held.saturating_add(bytes) <= budget || held == 0 {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// What the ready files in `conversions/` take, in bytes.
    async fn held_bytes(&self) -> Result<u64, DbError> {
        let held = sqlx::query_scalar!(
            r#"SELECT IFNULL(SUM(bytes), 0) AS "n!: i64" FROM download_files WHERE state = 'ready'"#
        )
        .fetch_one(self.db().read())
        .await?;
        Ok(u64::try_from(held).unwrap_or(0))
    }

    /// Room on the data folder's disk, where `conversions/` is: enough
    /// where it can't be read.
    pub(super) async fn room(&self) -> Room {
        let folder = self.inner.folder.clone();
        let path: PathBuf =
            if folder.exists() { folder } else { folder.parent().map_or(folder.clone(), std::path::Path::to_path_buf) };
        let space = tokio::task::spawn_blocking(move || machine::free_and_total(&path)).await.ok().flatten();
        match space {
            Some((free, _)) if free < machine::NEARLY_FULL_BYTES => Room::NearlyFull,
            Some((free, total)) if machine::low(free, total) => Room::Low,
            _ => Room::Enough,
        }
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

/// About how big a converted file of `duration_ms` at `video_kbps` is, in
/// bytes: its video and audio at their bitrates.
pub(super) fn estimate(video_kbps: u32, duration_ms: Option<i64>) -> u64 {
    let ms = u64::try_from(duration_ms.unwrap_or(0)).unwrap_or(0);
    // kbit/s × ms = bits; ÷ 8 for bytes.
    (u64::from(video_kbps) + AUDIO_KBPS).saturating_mul(ms) / 8
}

struct ClearUp(Downloads);

impl Handler for ClearUp {
    fn kind(&self) -> &'static str {
        CLEAR_UP
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let cleared = self.0.clear_up().await.map_err(|err| JobError::retry(err.to_string()))?;
            let done = cleared.files + cleared.ended;
            if done == 0 {
                job.nothing_to_do();
            } else {
                job.done(u64::try_from(done).unwrap_or(u64::MAX));
                job.summary(format!(
                    "Removed {} converted downloads nobody collected and {} ended downloads",
                    cleared.files, cleared.ended
                ));
            }
            Ok(Done::Finished)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_size_is_guessed_from_its_bitrates() {
        // Ten minutes at 720p's 4,000 kbit/s and the audio's 192.
        assert_eq!(estimate(4000, Some(600_000)), 314_400_000);
        assert_eq!(estimate(4000, None), 0, "unknown: only what's held already counts");
        assert_eq!(estimate(4000, Some(-5)), 0);
    }
}
