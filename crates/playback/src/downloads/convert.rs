//! A converted download's file made (playback.md#converted-downloads): a
//! [`DOWNLOADS`](super::DOWNLOADS) job per file asks the transcoder for a
//! whole-file conversion to an MP4 of H.264 and stereo AAC at the file's
//! size, HDR tone mapped to SDR and a picture subtitle burned in, follows
//! it, taking each new prefix, over HTTP whether the transcoder is beside the
//! server or on another computer, into `conversions/`, with a SHA-256 of
//! each 8 MiB chunk for devices to check what they fetch. The copy's text
//! subtitles are read out beside it as WebVTT.
//!
//! Playback comes first: a conversion doesn't start while streams use every
//! video conversion the server allows, and gives way when one needs its
//! place, or when a better download conversion waits for the slot. The
//! transcoder can't go on with a file from partway, so one that gave way
//! starts again from the start when its turn comes back.

use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::Duration;

use catalog::Access;
use jobs::{BoxFuture, Claim, Done, Handler, JobCx, JobError};
use sha2::{Digest, Sha256};
use sources_api::SourceError;
use transcoder_api::{
    AudioCodec, AudioMode, AudioRequest, ConversionState, FileContainer, JobRequest, MediaInfo, OutputRange,
    StreamKind, SubtitleBurnRequest, SubtitleRequest, TranscodeOptions, VideoCodec, VideoMode, VideoRequest,
};
use uuid::Uuid;

use super::clear::{Room, estimate};
use super::progressive::{Budget, Taken, Transfer};
use super::{DOWNLOADS, Downloads, SUBTITLES_AT_MOST, Size, State, TRANSCODER_SLOT, why};
use crate::sidecars;
use crate::transcoder::{Transcoder, TranscoderError, Unlocated, WHOLE_SUBTITLES_TIMEOUT};

/// How often a conversion is asked how far it has come, unless a test says
/// otherwise ([`Downloads::set_look_every`]).
pub(super) const LOOK_EVERY: Duration = Duration::from_secs(2);
/// Check whether work is still needed every three looks (6 seconds).
/// Report progress every three prefix polls (750 ms) at most.
const QUEUE_EVERY: u32 = 3;
/// How often a download whose subtitles are read out looks whether to stop.
const STOP_LOOK_EVERY: Duration = Duration::from_secs(1);
/// How long a conversion that gave way waits before it's tried again.
const GIVE_WAY: Duration = Duration::from_secs(60);
/// A share of progress worth telling.
const PROGRESS_STEP: f64 = 0.01;
/// Looks at the transcoder that may fail in a row before the job does.
const UNREACHABLE_AT_MOST: u32 = 5;
/// Looks between two checks of the disk's room while converting: about
/// every 30 seconds.
const ROOM_EVERY: u32 = 15;
/// How long a conversion waits for room (the budget, or the disk) before
/// it looks again.
const WAIT_FOR_ROOM: Duration = Duration::from_secs(10 * 60);
/// How long a file the disk can never hold waits before it fails: the
/// disk may yet be cleared, or grow.
const NO_ROOM_FAILS_MS: i64 = super::DAY_MS;

/// The [`DOWNLOADS`] jobs' handler.
pub(super) struct Converter(pub(super) Downloads);

impl Handler for Converter {
    fn kind(&self) -> &'static str {
        DOWNLOADS
    }

    fn claims(&self, _: &str) -> Vec<Claim> {
        vec![Claim::new(TRANSCODER_SLOT, 1)]
    }

    fn run<'a>(&'a self, job: JobCx) -> BoxFuture<'a, Result<Done, JobError>> {
        Box::pin(async move {
            let Ok(file) = Uuid::parse_str(&job.subject) else {
                return Err(JobError::give_up("the subject isn't a file's id"));
            };
            let done = self.0.convert(&job, file).await;
            if let Err(err) = self.0.turn_over(file).await {
                tracing::warn!(%file, "a waiting converted download's video can't be forgotten: {err}");
            }
            // The next of each person's turn, whatever came of this one.
            if let Err(err) = self.0.after(file).await {
                tracing::warn!(%file, "the next converted downloads can't be queued: {err}");
            }
            done
        })
    }

    /// Retried as long as it may be (about 3 days): its file fails, and
    /// the person's turn goes to their next. Either failing, the queue
    /// tries both again.
    fn gave_up<'a>(&'a self, subject: &'a str, error: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let Ok(file) = Uuid::parse_str(subject) else { return Ok(()) };
            self.0
                .failed(file, why::GAVE_UP, Some(error))
                .await
                .map_err(|err| format!("a converted download that can't be made can't be marked so: {err}"))?;
            self.0.after(file).await.map_err(|err| format!("the next converted downloads can't be queued: {err}"))
        })
    }
}

/// What a file is made of, as its row says.
struct FileRow {
    budget: Option<Budget>,
    copy: Uuid,
    work: Uuid,
    size: Size,
    audio: i64,
    burned: i64,
    /// Since when it has waited for a disk that can't hold it.
    no_room_since: Option<i64>,
}

impl Downloads {
    async fn convert(&self, job: &JobCx, file: Uuid) -> Result<Done, JobError> {
        let row = match self.file_to_make(file).await {
            Ok(Some(row)) => row,
            Ok(None) => {
                job.nothing_to_do();
                return Ok(Done::Finished);
            }
            Err(err) => return Err(JobError::retry(err.to_string())),
        };
        if self.let_go_unneeded(file).await? {
            job.nothing_to_do();
            return Ok(Done::Finished);
        }
        let Some(transcoder) = self.inner.playback.transcoders().current() else {
            return Err(JobError::retry("the transcoder isn't running"));
        };
        if self.streams_need_it() {
            return Ok(Done::GaveWay(GIVE_WAY));
        }
        // Before the input is found: a change after shows as one.
        self.made_from(file).await.map_err(retry)?;
        let (input, media, source_bytes) = match self.input(&row).await {
            Ok(found) => found,
            Err(Unmade::Gone(why)) => {
                return self.cannot_make(job, file, why, None).await;
            }
            Err(Unmade::Later(why)) => return Err(self.unread(file, why).await),
        };
        // Below the data folder's disk-space warning, kept files go, oldest
        // kept first, then new conversions wait (ops.md#disk-space); past the
        // budget, kept files go first, then the oldest file no device is
        // collecting, else this waits. The file's size is
        // guessed from its bitrates, never more than the copy's own.
        let asked = row.size;
        let original = match row.size {
            Size::Original if row.burned < 0 => {
                let plan = super::FilePlan {
                    budget: None,
                    copy: row.copy,
                    size: row.size,
                    audio: row.audio,
                    burned: row.burned,
                    subtitles: Vec::new(),
                    instead: super::original::instead(&media),
                };
                self.original_for(file, plan, &media, source_bytes).await.map_err(retry)?
            }
            _ => None,
        };
        let row = as_made(row, &media, original);
        if row.size != asked {
            // Recorded as what it's made at, so it's said so, and said once;
            // where that kind is made already, its downloads take that file.
            if !self.made_at(file, row.size).await.map_err(retry)? {
                job.nothing_to_do();
                return Ok(Done::Finished);
            }
            tracing::info!(%file, size = row.size.as_str(), "a converted download's copy can no longer be copied as it is");
        }
        let video_kbps = row.budget.map(|b| b.video_kbps).or_else(|| row.size.kbps()).or(original).unwrap_or(0);
        let mut estimated = estimate(video_kbps, media.duration_ms);
        if source_bytes > 0 {
            estimated = estimated.min(source_bytes);
        }
        // One the disk can't hold even with every other converted file
        // gone would wait for good, holding its person's turn: it fails
        // once that has lasted a day.
        if self.never_fits(estimated).await.map_err(retry)? {
            if self.no_room_since(file).await.map_err(retry)? <= self.now().saturating_sub(NO_ROOM_FAILS_MS) {
                let message = "the data folder's disk can't hold it";
                return self.cannot_make(job, file, why::NO_ROOM, Some(message)).await;
            }
            return Ok(self.waits(job, file, "disk_space"));
        }
        if row.no_room_since.is_some() {
            self.room_again(file).await.map_err(retry)?;
        }
        if !self.room_for(0, Room::Enough).await.map_err(retry)?.0 {
            return Ok(self.waits(job, file, "disk_space"));
        }
        if !self.make_room(estimated).await.map_err(retry)?.0 {
            return Ok(self.waits(job, file, "space_for_downloads"));
        }
        // Taking it mustn't leave the disk nearly full either.
        if !self.room_for(estimated, Room::Low).await.map_err(retry)?.0 {
            return Ok(self.waits(job, file, "disk_space"));
        }
        // Before the conversion, which takes far longer: one of a file that
        // can't be read to its end would be for nothing.
        let subtitles = if row.budget.is_some() {
            // Only device downloads need separate WebVTT files.
            ReadOut::default()
        } else {
            match self.read_out_subtitles(job, &transcoder, file, &input, &media).await? {
                Ok(subtitles) => subtitles,
                Err(stopped) => return Ok(stopped),
            }
        };
        let request = request(&row, &input, &media);
        let status = match transcoder.create_conversion(&request).await {
            Ok(status) => status,
            Err(err @ TranscoderError::Refused { status: 400 | 404 | 422, .. }) => {
                return self.cannot_make(job, file, why::CONVERSION, Some(&err.to_string())).await;
            }
            Err(err) if err.is_unread() => return Err(self.unread(file, err).await),
            Err(err) => return Err(JobError::retry(err.to_string())),
        };
        let id = status.id;
        // Whatever comes of following it, it's never left running in the
        // transcoder: a database error on the way included.
        let mut transfer = Transfer::new(self, file);
        let followed = self.follow(job, &transcoder, &id, file, &mut transfer, estimated).await;
        let _ = transcoder.delete_conversion(&id).await;
        match followed {
            Ok(Some(stopped)) => return Ok(stopped),
            Ok(None) => {}
            Err(err) => {
                self.queued_again(file).await.map_err(retry)?;
                return Err(err);
            }
        }
        let (attempt, bytes, chunks) = match transfer.finish().await {
            Ok(made) => made,
            Err(err) => {
                self.queued_again(file).await.map_err(retry)?;
                return Err(retry(err));
            }
        };
        let subtitles = subtitles.keep().await;
        if let Err(err) = self.ready(file, attempt, bytes, &chunks, &subtitles).await {
            self.remove_files(file, &subtitles).await;
            self.queued_again(file).await.map_err(retry)?;
            return Err(retry(err));
        }
        job.item_done(file);
        tracing::info!(%file, bytes, "a converted download was made");
        Ok(Done::Finished)
    }

    /// Follows conversion `id` of `file` until it's done (`None`: its
    /// file is whole) or it stops (`Some`, how). The caller removes
    /// it from the transcoder, however it ends.
    async fn follow(
        &self,
        job: &JobCx,
        transcoder: &Transcoder,
        id: &str,
        file: Uuid,
        transfer: &mut Transfer<'_>,
        mut reserved: u64,
    ) -> Result<Option<Done>, JobError> {
        self.converting(file, 0.0).await.map_err(retry)?;
        let mut told = 0.0;
        let mut unreachable = 0;
        let mut conflicts = 0;
        let mut looks = 0u32;
        let look_every = *self.inner.look_every.read().unwrap_or_else(PoisonError::into_inner);
        let every = look_every.min(Duration::from_millis(250));
        let ticks = u32::try_from(look_every.as_nanos().checked_div(every.as_nanos()).unwrap_or(1)).unwrap_or(1);
        loop {
            // Take short looks for new bytes, keeping queue and disk work
            // on the slower schedule.
            tokio::time::sleep(every).await;
            looks = looks.wrapping_add(1);
            let queue_look = looks.is_multiple_of(QUEUE_EVERY * ticks);
            if queue_look && self.let_go_unneeded(file).await? {
                return Ok(Some(Done::Finished));
            }
            if job.should_stop() || self.streams_need_it() {
                self.queued_again(file).await.map_err(retry)?;
                return Ok(Some(Done::GaveWay(GIVE_WAY)));
            }
            // The data folder's disk is nearly full: it stops.
            if looks.is_multiple_of(ROOM_EVERY * ticks) && !self.room_for(0, Room::Low).await.map_err(retry)?.0 {
                return self.stopped_for_room(job, file).await.map(Some);
            }
            let status = match transcoder.conversion(id).await {
                Ok(status) => {
                    unreachable = 0;
                    status
                }
                // The transcoder restarted, and forgot it: asked again.
                Err(TranscoderError::Refused { status: 404, .. }) => {
                    self.queued_again(file).await.map_err(retry)?;
                    return Ok(Some(Done::GaveWay(Duration::ZERO)));
                }
                Err(err) => {
                    unreachable += 1;
                    if unreachable >= UNREACHABLE_AT_MOST {
                        return Err(JobError::retry(err.to_string()));
                    }
                    continue;
                }
            };
            if status.id != id {
                return Err(JobError::retry("the transcoder answered for a different conversion"));
            }
            match status.state {
                ConversionState::Queued => continue,
                ConversionState::Running | ConversionState::Done => {}
                ConversionState::Failed => {
                    let message = status.error.unwrap_or_default();
                    if status.unread {
                        return Err(self.unread(file, message).await);
                    }
                    // Nor has it failed for no one.
                    if self.let_go_unneeded(file).await? {
                        return Ok(Some(Done::Finished));
                    }
                    return self.cannot_make(job, file, why::CONVERSION, Some(&message)).await.map(Some);
                }
            }
            let done = status.state == ConversionState::Done;
            if done && self.let_go_unneeded(file).await? {
                return Ok(Some(Done::Finished));
            }
            if transfer.changed(&status) {
                transfer.reset();
                told = 0.0;
                self.converting(file, 0.0).await.map_err(retry)?;
            }
            let end = if done {
                status.size.filter(|size| *size > 0).ok_or_else(|| JobError::retry("missing converted file size"))?
            } else {
                status.available
            };
            if done && status.attempt.is_some() && status.available != end {
                return Err(JobError::retry("converted file size differs from its prefix"));
            }
            let adding = end.checked_sub(transfer.bytes()).ok_or_else(|| JobError::retry("shorter conversion"))?;
            if adding > 0 {
                if !self.room_for(adding, Room::Low).await.map_err(retry)?.0 {
                    return self.stopped_for_room(job, file).await.map(Some);
                }
                if end > reserved {
                    if !self.make_room(end).await.map_err(retry)?.0 {
                        self.queued_again(file).await.map_err(retry)?;
                        return Ok(Some(self.waits(job, file, "space_for_downloads")));
                    }
                    reserved = end;
                }
                let taking = transfer.take(job, transcoder, &status, end);
                tokio::pin!(taking);
                let taken = loop {
                    tokio::select! {
                        result = &mut taking => break result.map_err(retry)?,
                        () = tokio::time::sleep(STOP_LOOK_EVERY) => {}
                    }
                    if self.let_go_unneeded(file).await? {
                        return Ok(Some(Done::Finished));
                    }
                    if job.should_stop() || self.streams_need_it() {
                        self.queued_again(file).await.map_err(retry)?;
                        return Ok(Some(Done::GaveWay(GIVE_WAY)));
                    }
                };
                // A fallback or restart can replace the attempt
                // between the status and prefix requests.
                if matches!(taken, Taken::Repoll) {
                    conflicts += 1;
                    if conflicts >= UNREACHABLE_AT_MOST {
                        return Err(JobError::retry("conversion prefix unavailable"));
                    }
                    continue;
                }
                conflicts = 0;
            }
            if done {
                return Ok(None);
            }
            if looks.is_multiple_of(QUEUE_EVERY) && status.duration_ms > 0 && status.progress - told >= PROGRESS_STEP {
                told = status.progress;
                self.converting(file, status.progress.clamp(0.0, 0.99)).await.map_err(retry)?;
            }
        }
    }

    /// `file` can't be made, which trying again wouldn't change: it and its
    /// downloads fail for `why`, and so does the run. `message` is for the
    /// log alone, as it may name the file.
    async fn cannot_make(&self, job: &JobCx, file: Uuid, why: &str, message: Option<&str>) -> Result<Done, JobError> {
        self.failed(file, why, message).await.map_err(retry)?;
        job.failed_because(why);
        job.summary("The download couldn't be made");
        Ok(Done::Finished)
    }

    /// Lets `file` go if no download needs it any more: whether it did.
    async fn let_go_unneeded(&self, file: Uuid) -> Result<bool, JobError> {
        if self.needed(file).await.map_err(retry)? {
            return Ok(false);
        }
        self.release(file).await.map_err(retry)?;
        // A new request can join before release takes the writer.
        Ok(!self.needed(file).await.map_err(retry)?)
    }

    /// The data folder's disk is nearly full: the conversion stops (the
    /// caller removes it from the transcoder), its file queued again, and
    /// waits for room.
    async fn stopped_for_room(&self, job: &JobCx, file: Uuid) -> Result<Done, JobError> {
        self.queued_again(file).await.map_err(retry)?;
        tracing::warn!(%file, "a converted download stopped: the data folder's disk is nearly full");
        job.summary("Stopped partway");
        Ok(self.waits(job, file, "disk_space"))
    }

    /// The conversion waits for room, `why` (`disk_space`, or
    /// `space_for_downloads` for the budget), and looks again later in its
    /// class, so a download someone waits for still comes first: History
    /// says what it waits for.
    fn waits(&self, job: &JobCx, file: Uuid, why: &str) -> Done {
        tracing::info!(%file, why, "a converted download waits for room");
        job.waiting_for(why);
        Done::HeldInClass(WAIT_FOR_ROOM)
    }

    /// Whether the data folder's disk can't hold a file of about `bytes`
    /// even with every converted file there gone: it would leave the disk
    /// nearly full.
    async fn never_fits(&self, bytes: u64) -> Result<bool, db::DbError> {
        let held = self.held_bytes().await?;
        Ok(self.room_after(bytes, held).await == Room::NearlyFull)
    }

    /// Since when `file` has waited for a disk that can't hold it: now, if
    /// it only starts to.
    async fn no_room_since(&self, file: Uuid) -> Result<i64, db::DbError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        let since = sqlx::query_scalar!(
            r#"UPDATE download_files SET no_room_since = IFNULL(no_room_since, ?2) WHERE id = ?1
               RETURNING no_room_since AS "since!: i64""#,
            file,
            now
        )
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(since.unwrap_or(now))
    }

    /// The disk could hold `file` after all: its wait for a day starts
    /// again, should it come back.
    async fn room_again(&self, file: Uuid) -> Result<(), db::DbError> {
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE download_files SET no_room_since = NULL WHERE id = ?1 AND no_room_since IS NOT NULL",
            file
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Records `file`, and its downloads, as made at `size`, as an original
    /// whose copy can no longer be copied is. Where a file of that kind is
    /// there already, its downloads take that one instead (a failed one
    /// gives way), as a download asked for now would: false then, and
    /// `file` is gone, its turn gone to the next of whose it was.
    async fn made_at(&self, file: Uuid, size: Size) -> Result<bool, db::DbError> {
        let size = size.as_str();
        let now = self.now();
        let mut tx = self.db().write().await?;
        let other = sqlx::query!(
            r#"SELECT o.id AS "id!: Uuid", o.state FROM download_files f JOIN download_files o
                   ON o.copy_id = f.copy_id AND o.audio = f.audio AND o.burned = f.burned AND o.size = ?2
               WHERE f.id = ?1"#,
            file,
            size
        )
        .fetch_optional(&mut *tx)
        .await?;
        let mut stale = None;
        let moved = match other {
            Some(other) if other.state != "failed" => {
                // Needed again: no longer the first to go.
                sqlx::query!("UPDATE download_files SET kept = NULL WHERE id = ?1", other.id).execute(&mut *tx).await?;
                let ready = other.state == "ready";
                let moved = sqlx::query!(
                    r#"UPDATE downloads SET file_id = ?2, size = ?3,
                           state = CASE WHEN ?4 THEN 'ready' ELSE 'queued' END,
                           ready = CASE WHEN ?4 THEN ?5 ELSE ready END
                       WHERE file_id = ?1
                       RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid""#,
                    file,
                    other.id,
                    size,
                    ready,
                    now
                )
                .fetch_all(&mut *tx)
                .await?;
                let turn = sqlx::query_scalar!(
                    r#"DELETE FROM download_files WHERE id = ?1 RETURNING turn_of AS "turn?: Uuid""#,
                    file
                )
                .fetch_optional(&mut *tx)
                .await?
                .flatten();
                tx.commit().await?;
                let whose = moved.iter().map(|r| r.profile).chain(turn).collect();
                self.tell(moved.into_iter().map(|r| (r.profile, r.id)));
                // Here, as nothing says afterwards whose it was.
                if let Err(err) = self.queue_next_of(whose).await {
                    tracing::warn!(%file, "the next converted downloads can't be queued: {err}");
                }
                return Ok(false);
            }
            other => {
                // A failed one, whose downloads failed with it, gives way.
                if let Some(other) = other {
                    let subtitles =
                        sqlx::query_scalar!("DELETE FROM download_files WHERE id = ?1 RETURNING subtitles", other.id)
                            .fetch_one(&mut *tx)
                            .await?;
                    stale = Some((other.id, subtitles));
                }
                sqlx::query!("UPDATE download_files SET size = ?2 WHERE id = ?1", file, size).execute(&mut *tx).await?;
                sqlx::query!(
                    r#"UPDATE downloads SET size = ?2 WHERE file_id = ?1
                       RETURNING id AS "id!: Uuid", profile_id AS "profile!: Uuid""#,
                    file,
                    size
                )
                .fetch_all(&mut *tx)
                .await?
            }
        };
        tx.commit().await?;
        if let Some((gone, subtitles)) = stale {
            self.remove_files(gone, &super::parse_tracks(&subtitles)).await;
        }
        self.tell(moved.into_iter().map(|r| (r.profile, r.id)));
        Ok(true)
    }

    /// A file to make: one queued or converting.
    async fn file_to_make(&self, file: Uuid) -> Result<Option<FileRow>, db::DbError> {
        let row = sqlx::query!(
            r#"SELECT f.copy_id AS "copy!: Uuid", f.size, f.audio, f.burned, f.no_room_since,
                      (SELECT d.work_id FROM downloads d WHERE d.file_id = f.id LIMIT 1) AS "work?: Uuid"
               FROM download_files f WHERE f.id = ?1 AND f.state IN ('queued', 'converting')"#,
            file
        )
        .fetch_optional(self.db().read())
        .await?;
        Ok(row.and_then(|r| {
            let (size, budget) = super::progressive::from_key(&r.size)?;
            Some(FileRow {
                copy: r.copy,
                work: r.work?,
                budget,
                size,
                audio: r.audio,
                burned: r.burned,
                no_room_since: r.no_room_since,
            })
        }))
    }

    /// Whether streams use every video conversion the server allows now,
    /// so a download's would take one from a player.
    fn streams_need_it(&self) -> bool {
        let playback = &self.inner.playback;
        let Some((streams, video)) = playback.conversion_limits() else { return false };
        let (streaming, converting) = playback.conversions_now();
        streaming >= streams || converting >= video
    }

    /// Where the transcoder reads the copy, its probe, and its size in
    /// bytes (0 where it isn't known).
    async fn input(&self, row: &FileRow) -> Result<(String, MediaInfo, u64), Unmade> {
        let catalog = self.inner.playback.catalog();
        let work = catalog
            .work_to_play(&Access::everything(), row.work)
            .await
            .map_err(|err| Unmade::Later(err.to_string()))?
            .ok_or(Unmade::Gone(why::COPY_GONE))?;
        let copy = work.copies.into_iter().find(|c| c.id == row.copy).ok_or(Unmade::Gone(why::COPY_GONE))?;
        let media = super::offered(&copy).map_err(|_| Unmade::Gone(why::CONVERSION))?;
        let part = copy.parts.into_iter().next().ok_or(Unmade::Gone(why::CONVERSION))?;
        let connections = self.inner.playback.connections();
        let locator = match crate::transcoder::locate(connections, part.connection, &part.root, &part.path).await {
            Ok(locator) => locator,
            Err(Unlocated::Closed) => return Err(Unmade::Later("the copy's connection isn't open".into())),
            Err(Unlocated::Unusable) => return Err(Unmade::Gone(why::CONVERSION)),
            Err(Unlocated::Source(SourceError::NotFound)) => return Err(Unmade::Gone(why::COPY_GONE)),
            Err(Unlocated::Source(err)) => return Err(Unmade::Later(err.to_string())),
        };
        let input = crate::sessions::for_transcoder(locator).ok_or(Unmade::Gone(why::CONVERSION))?;
        Ok((input, media, u64::try_from(part.size).unwrap_or(0)))
    }

    /// Reads the copy's text subtitles out as WebVTT, each as streaming makes
    /// them, for the file about to be made; or how it stopped, as a conversion
    /// does ([`Downloads::follow`]). One that can't be made is left out; a file
    /// that can't be read to its end now, or a transcoder that is away, is an
    /// error.
    async fn read_out_subtitles(
        &self,
        job: &JobCx,
        transcoder: &Transcoder,
        file: Uuid,
        input: &str,
        media: &MediaInfo,
    ) -> Result<Result<ReadOut, Done>, JobError> {
        let tracks = media.streams.iter().filter(|s| s.kind == StreamKind::Subtitle && crate::subtitles::is_text(s));
        let mut read = ReadOut::default();
        for track in tracks.take(SUBTITLES_AT_MOST) {
            let request = SubtitleRequest {
                path: input.to_owned(),
                stream_index: Some(track.index),
                ..SubtitleRequest::default()
            };
            // The transcoder goes on reading for whoever asks next.
            let clock = self.inner.playback.context().clock();
            let asked = clock.elapsed();
            let answer = transcoder.whole_subtitles(&request);
            tokio::pin!(answer);
            let answer = loop {
                tokio::select! {
                    answer = &mut answer => break answer,
                    () = tokio::time::sleep(STOP_LOOK_EVERY) => {}
                }
                if self.let_go_unneeded(file).await? {
                    return Ok(Err(Done::Finished));
                }
                if job.should_stop() || self.streams_need_it() {
                    return Ok(Err(Done::GaveWay(GIVE_WAY)));
                }
            };
            let text = match answer {
                Ok(text) => text,
                Err(err) if err.is_unread() => return Err(self.unread(file, err).await),
                // Not one that took too long, which would again.
                Err(err) if err.is_away() && clock.elapsed().saturating_sub(asked) < WHOLE_SUBTITLES_TIMEOUT => {
                    return Err(JobError::retry(err.to_string()));
                }
                Err(err) => {
                    tracing::warn!(%file, track = track.index, "a converted download's subtitles can't be read out: {err}");
                    continue;
                }
            };
            if let Err(err) = read.add(track.index, self.subtitle_path(file, track.index), &text).await {
                tracing::warn!(%file, "a converted download's subtitles can't be written: {err}");
            }
        }
        Ok(Ok(read))
    }

    /// The file is converting, this far: so are its downloads waiting on it.
    /// At 0 it has just been handed to the transcoder; its rate is counted
    /// from the first progress past that, once the transcoder runs it.
    async fn converting(&self, file: Uuid, progress: f64) -> Result<(), db::DbError> {
        let now = self.now();
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE download_files SET state = 'converting', progress = ?2,
                    started = CASE WHEN ?2 = 0 THEN NULL WHEN started IS NULL THEN ?3 ELSE started END,
                    started_progress = CASE WHEN ?2 = 0 THEN NULL WHEN started IS NULL THEN ?2 ELSE started_progress END
             WHERE id = ?1 AND state IN ('queued', 'converting')",
            file,
            progress,
            now
        )
        .execute(&mut *tx)
        .await?;
        // Those that begin converting now change state; the rest only move on.
        let began: std::collections::HashSet<Uuid> = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM downloads WHERE file_id = ?1 AND state = 'queued'"#,
            file
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
        let moved = move_downloads(&mut tx, file, State::Converting, self.now(), None).await?;
        tx.commit().await?;
        let (began, on): (Vec<_>, Vec<_>) = moved.into_iter().partition(|(_, id)| began.contains(id));
        self.tell(began);
        self.tell_as(on, true);
        Ok(())
    }

    /// Its turn is over: still queued (it waits for room, or its copy's file
    /// can't be read now), which video it copies is looked at again at the
    /// next ([`Downloads::original_for`]), so what this one found keeps no
    /// device from it.
    async fn turn_over(&self, file: Uuid) -> Result<(), db::DbError> {
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE download_files SET video = NULL WHERE id = ?1 AND state = 'queued' AND video IS NOT NULL",
            file
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The conversion gave way, or must start again: it's queued.
    async fn queued_again(&self, file: Uuid) -> Result<(), db::DbError> {
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE download_files SET state = 'queued', progress = 0, started = NULL, started_progress = NULL WHERE id = ?1 AND state = 'converting'",
            file
        )
        .execute(&mut *tx)
        .await?;
        let moved = move_downloads(&mut tx, file, State::Queued, self.now(), None).await?;
        tx.commit().await?;
        self.tell(moved);
        Ok(())
    }

    /// The copy's file can't be read now, or not to its end, `why`: queued, and
    /// tried again as often as any that fails. Its person's next download goes on
    /// meanwhile (queue_next): a bad spot on a disk may be there for good.
    async fn unread(&self, file: Uuid, why: impl std::fmt::Display) -> JobError {
        let marked = async {
            let mut tx = self.db().write().await?;
            sqlx::query!("UPDATE download_files SET error = ?2 WHERE id = ?1", file, super::UNREAD)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            self.queued_again(file).await
        };
        if let Err(err) = marked.await {
            tracing::warn!(%file, "a converted download that can't be read can't be queued again: {err}");
        }
        JobError::retry(format!("the copy's file can't be read: {why}"))
    }

    /// Records what the copy's file is as its conversion starts, so a
    /// kept file made from what it no longer is isn't taken
    /// (find_or_make_file).
    async fn made_from(&self, file: Uuid) -> Result<(), db::DbError> {
        let mut tx = self.db().write().await?;
        sqlx::query!(
            "UPDATE download_files
             SET source = (SELECT hex(p.file_id) || ':' || s.size || ':' || IFNULL(s.modified, '')
                           FROM copy_parts p JOIN files s ON s.id = p.file_id
                           WHERE p.copy_id = download_files.copy_id ORDER BY p.position LIMIT 1)
             WHERE id = ?1",
            file
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The file is made: its downloads are ready for their devices.
    async fn ready(
        &self,
        file: Uuid,
        attempt: Uuid,
        bytes: u64,
        chunks: &[String],
        subtitles: &[i64],
    ) -> Result<(), db::DbError> {
        let now = self.now();
        let bytes = i64::try_from(bytes).unwrap_or(i64::MAX);
        let made = super::json(subtitles);
        let chunks = serde_json::to_string(chunks).unwrap_or_else(|_| "[]".into());
        let mut tx = self.db().write().await?;
        let kept = sqlx::query!(
            "UPDATE download_files SET state = 'ready', progress = 1, bytes = ?2, chunks = ?3, subtitles = ?4,
                 ready = ?5, error = NULL, attempt = ?6
             WHERE id = ?1",
            file,
            bytes,
            chunks,
            made,
            now,
            attempt
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let moved = move_downloads(&mut tx, file, State::Ready, now, None).await?;
        tx.commit().await?;
        // Every download let it go meanwhile: it isn't kept.
        if kept == 0 {
            self.remove_files(file, subtitles).await;
        }
        self.tell(moved);
        Ok(())
    }

    /// The file can't be made: it and the downloads waiting on it fail,
    /// with why.
    async fn failed(&self, file: Uuid, why: &str, message: Option<&str>) -> Result<(), db::DbError> {
        if let Some(message) = message {
            tracing::warn!(%file, "a converted download can't be made: {message}");
        }
        let now = self.now();
        let mut tx = self.db().write().await?;
        sqlx::query!("UPDATE download_files SET state = 'failed', error = ?2, progress = 0, started = NULL, started_progress = NULL WHERE id = ?1", file, why)
            .execute(&mut *tx)
            .await?;
        let moved = move_downloads(&mut tx, file, State::Failed, now, Some(why)).await?;
        tx.commit().await?;
        self.tell(moved);
        Ok(())
    }

    /// Queues the next turn of each person with a download of `file`, and
    /// of the one whose turn it was, or is while it can't be read.
    async fn after(&self, file: Uuid) -> Result<(), db::DbError> {
        let mut profiles: Vec<Uuid> =
            sqlx::query_scalar!(r#"SELECT DISTINCT profile_id AS "id!: Uuid" FROM downloads WHERE file_id = ?1"#, file)
                .fetch_all(self.db().read())
                .await?;
        let turn: Option<Uuid> = sqlx::query_scalar!(
            r#"SELECT turn_of AS "turn?: Uuid" FROM download_files
               WHERE id = ?1 AND (state IN ('ready', 'failed') OR error IS NOT NULL)"#,
            file
        )
        .fetch_optional(self.db().read())
        .await?
        .flatten();
        profiles.extend(turn);
        self.queue_next_of(profiles).await
    }

    /// Queues the next turn of each of `profiles`.
    pub(super) async fn queue_next_of(&self, mut profiles: Vec<Uuid>) -> Result<(), db::DbError> {
        profiles.sort();
        profiles.dedup();
        for profile in profiles {
            self.queue_next(profile).await?;
        }
        Ok(())
    }

    /// Tells each profile of its downloads that changed.
    pub(super) fn tell(&self, moved: impl IntoIterator<Item = (Uuid, Uuid)>) {
        self.tell_as(moved, false);
    }

    /// As [`Downloads::tell`]; with `progress`, of downloads only further on.
    fn tell_as(&self, moved: impl IntoIterator<Item = (Uuid, Uuid)>, progress: bool) {
        let mut by_profile: std::collections::HashMap<Uuid, Vec<Uuid>> = std::collections::HashMap::new();
        for (profile, download) in moved {
            by_profile.entry(profile).or_default().push(download);
        }
        for (profile, downloads) in by_profile {
            self.tell_changed(super::Changed { profile, downloads, progress });
        }
    }
}

/// Moves the downloads waiting on `file` (queued or converting) to `to`:
/// `converting`, `queued` again (those converting), `ready` as of `now`, or
/// `failed` as of `now`, with `why`. Each moved, as (profile, download),
/// to be told once the transaction is committed.
async fn move_downloads(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    file: Uuid,
    to: State,
    now: i64,
    why: Option<&str>,
) -> Result<Vec<(Uuid, Uuid)>, db::DbError> {
    let to = to.as_str();
    let moved = sqlx::query!(
        r#"UPDATE downloads SET state = ?2,
               ready = CASE WHEN ?2 = 'ready' THEN ?3 ELSE ready END,
               ended = CASE WHEN ?2 = 'failed' THEN ?3 ELSE ended END,
               error = CASE WHEN ?2 = 'failed' THEN ?4 ELSE error END
           WHERE file_id = ?1 AND (state = 'converting' OR (state = 'queued' AND ?2 <> 'queued'))
           RETURNING profile_id AS "profile!: Uuid", id AS "id!: Uuid", reader_device"#,
        file,
        to,
        now,
        why
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(moved.into_iter().filter(|r| r.reader_device.is_none()).map(|r| (r.profile, r.id)).collect())
}

/// The text subtitles read out for a file being made, by track, each beside its
/// place in `conversions/` until the file is there. Removed otherwise.
#[derive(Default)]
struct ReadOut(Vec<(i64, PathBuf)>);

impl ReadOut {
    async fn add(&mut self, track: i64, path: PathBuf, text: &[u8]) -> std::io::Result<()> {
        let part = part(&path);
        if let Some(folder) = part.parent() {
            tokio::fs::create_dir_all(folder).await?;
        }
        let written = tokio::fs::write(&part, text).await;
        match written {
            Ok(()) => self.0.push((track, path)),
            Err(_) => drop(tokio::fs::remove_file(&part).await),
        }
        written
    }

    /// Puts each in its place: the tracks there.
    async fn keep(mut self) -> Vec<i64> {
        let mut kept = Vec::new();
        for (track, path) in std::mem::take(&mut self.0) {
            match tokio::fs::rename(part(&path), &path).await {
                Ok(()) => kept.push(track),
                Err(err) => {
                    tracing::warn!("a converted download's subtitles can't be kept: {err}");
                    let _ = tokio::fs::remove_file(part(&path)).await;
                }
            }
        }
        kept
    }
}

impl Drop for ReadOut {
    fn drop(&mut self) {
        let left = std::mem::take(&mut self.0);
        if let (false, Ok(runtime)) = (left.is_empty(), tokio::runtime::Handle::try_current()) {
            runtime.spawn_blocking(move || {
                for (_, path) in left {
                    let _ = std::fs::remove_file(part(&path));
                }
            });
        }
    }
}

/// Where a file for `path` is until all of it is there.
pub(super) fn part(path: &Path) -> PathBuf {
    path.with_added_extension("part")
}

/// Why a file can't be made now.
enum Unmade {
    /// For good: its downloads fail, with why.
    Gone(&'static str),
    /// For now: tried again later.
    Later(String),
}

fn retry(err: impl std::fmt::Display) -> JobError {
    JobError::retry(err.to_string())
}

/// What a file is made as, now its copy is read again, `original` its
/// video's bitrate where it can be copied: the copy's file may have changed
/// since it was asked for (replaced by an HDR one, say), or a device
/// stopped saying it plays its video, and an original whose video can no
/// longer be copied is made at the ladder's largest within it instead.
fn as_made(row: FileRow, media: &MediaInfo, original: Option<u32>) -> FileRow {
    if row.size != Size::Original || original.is_some() {
        return row;
    }
    FileRow { size: super::original::instead(media), ..row }
}

/// The transcoder's request for a file: H.264 at its size and the ladder's
/// bitrate, SDR, stereo AAC, a picture subtitle burned in, in an MP4, made
/// at full speed. At [`Size::Original`], the video is copied as it is.
fn request(row: &FileRow, input: &str, media: &MediaInfo) -> JobRequest {
    let (max_width, max_height, max_bitrate_kbps) = match row.budget {
        Some(b) => (Some(b.max_width), None, Some(b.video_kbps)),
        None => (row.size.width(), row.size.lines(), row.size.kbps()),
    };
    let video = VideoRequest {
        mode: if row.size == Size::Original { VideoMode::Copy } else { VideoMode::Transcode },
        codec: VideoCodec::H264,
        max_width,
        max_height,
        max_bitrate_kbps,
        dynamic_range: OutputRange::Sdr,
        ..VideoRequest::default()
    };
    JobRequest {
        input: input.to_owned(),
        media: Some(sidecars::without(media)),
        video: Some(video),
        audio: (row.audio >= 0).then(|| AudioRequest {
            stream_index: Some(row.audio),
            mode: AudioMode::Transcode,
            codec: AudioCodec::Aac,
            channels: Some(super::DOWNLOAD_CHANNELS),
            bitrate_kbps: row.budget.map(|b| b.audio_kbps),
            ..AudioRequest::default()
        }),
        subtitle: (row.burned >= 0)
            .then_some(SubtitleBurnRequest { stream_index: Some(row.burned), external_path: None }),
        container: Some(FileContainer::Mp4),
        options: TranscodeOptions { throttle: false, in_memory: false, ..TranscodeOptions::default() },
        ..JobRequest::default()
    }
}

/// Each [`CHUNK_BYTES`](super::CHUNK_BYTES) of a file's SHA-256, as it
/// comes in pieces of any size.
#[derive(Default)]
pub(crate) struct Chunks {
    hash: Sha256,
    filled: u64,
    pub(super) bytes: u64,
    pub(super) done: Vec<String>,
}

impl Chunks {
    pub(crate) fn add(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let room = usize::try_from(super::CHUNK_BYTES - self.filled).unwrap_or(usize::MAX);
            let (now, rest) = bytes.split_at(room.min(bytes.len()));
            self.hash.update(now);
            self.filled += now.len() as u64;
            self.bytes += now.len() as u64;
            if self.filled == super::CHUNK_BYTES {
                self.close();
            }
            bytes = rest;
        }
    }

    fn close(&mut self) {
        let hash = std::mem::take(&mut self.hash).finalize();
        self.done.push(hash.iter().map(|b| format!("{b:02x}")).collect());
        self.filled = 0;
    }

    /// The file's size and its chunks' hashes, the last one short.
    pub(crate) fn finish(mut self) -> (u64, Vec<String>) {
        if self.filled > 0 {
            self.close();
        }
        (self.bytes, self.done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::CHUNK_BYTES;

    #[test]
    fn each_chunk_is_hashed_however_the_file_comes() {
        let size = usize::try_from(CHUNK_BYTES).unwrap() * 2 + 5;
        let file: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
        let mut whole = Chunks::default();
        whole.add(&file);
        let mut pieces = Chunks::default();
        for piece in file.chunks(1_000_003) {
            pieces.add(piece);
        }
        let (bytes, hashes) = whole.finish();
        assert_eq!(bytes, size as u64);
        assert_eq!(hashes.len(), 3, "two whole chunks and a short one");
        assert_eq!(pieces.finish().1, hashes);
        let first: String =
            Sha256::digest(&file[..usize::try_from(CHUNK_BYTES).unwrap()]).iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hashes[0], first);
    }

    #[test]
    fn a_download_is_an_sdr_h264_mp4_with_stereo_aac() {
        let row = FileRow {
            budget: None,
            copy: Uuid::nil(),
            work: Uuid::nil(),
            size: Size::P720,
            audio: 2,
            burned: -1,
            no_room_since: None,
        };
        let made = request(&row, "/m/a.mkv", &MediaInfo::default());
        let video = made.video.unwrap();
        assert_eq!((video.codec, video.dynamic_range), (VideoCodec::H264, OutputRange::Sdr));
        assert_eq!((video.max_width, video.max_height, video.max_bitrate_kbps), (Some(1280), Some(720), Some(4000)));
        let audio = made.audio.unwrap();
        assert_eq!((audio.stream_index, audio.codec, audio.channels), (Some(2), AudioCodec::Aac, Some(2)));
        assert_eq!(made.container, Some(FileContainer::Mp4));
        assert!(made.subtitle.is_none() && !made.options.throttle);
        let burned = request(&FileRow { burned: 4, ..row }, "/m/a.mkv", &MediaInfo::default());
        assert_eq!(burned.subtitle.and_then(|s| s.stream_index), Some(4));
    }

    #[test]
    fn an_original_whose_copy_changed_is_made_at_the_largest_size_within_it() {
        let row = || FileRow {
            budget: None,
            copy: Uuid::nil(),
            work: Uuid::nil(),
            size: Size::Original,
            audio: 1,
            burned: -1,
            no_room_since: None,
        };
        let film = |codec: &str| MediaInfo {
            duration_ms: Some(60_000),
            streams: vec![transcoder_api::MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: codec.into(),
                width: Some(1280),
                height: Some(720),
                bitrate: Some(5_000_000),
                ..transcoder_api::MediaStream::default()
            }],
            ..MediaInfo::default()
        };
        assert_eq!(as_made(row(), &film("h264"), Some(5_000)).size, Size::Original);
        let made = as_made(row(), &film("hevc"), None);
        assert_eq!(made.size, Size::P720);
        assert_eq!(request(&made, "/m/a.mkv", &film("hevc")).video.unwrap().mode, VideoMode::Transcode);
    }

    #[test]
    fn an_original_copies_the_video_and_converts_the_audio() {
        let row = FileRow {
            budget: None,
            copy: Uuid::nil(),
            work: Uuid::nil(),
            size: Size::Original,
            audio: 1,
            burned: -1,
            no_room_since: None,
        };
        let made = request(&row, "/m/a.mkv", &MediaInfo::default());
        let video = made.video.unwrap();
        assert_eq!(video.mode, VideoMode::Copy);
        assert_eq!((video.max_width, video.max_height, video.max_bitrate_kbps), (None, None, None));
        let audio = made.audio.unwrap();
        assert_eq!((audio.mode, audio.codec, audio.channels), (AudioMode::Transcode, AudioCodec::Aac, Some(2)));
        assert_eq!(made.container, Some(FileContainer::Mp4));
        assert!(made.subtitle.is_none());
    }
}
