//! Recording: a claim on a connection through tuning (it comes before
//! every viewer and is never taken over), the channel's stream written to
//! the recordings folder until the airing ends, its tuner failing over
//! between feeds as it does for viewers, and the channel tried again every
//! [`super::RecordTimings::retry`] when every feed failed. The finished
//! file is moved into the rule's library's folder under the recordings
//! folder, added as a copy of the program's work, and its rule's keeping
//! applied.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use catalog::FileFacts;
use live_api::times::Times;
use sources_api::SourcePath;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use uuid::Uuid;

use super::{CANCELED, Canceled, ENDED, GOING, Inner, Keep, RecordingState, Recordings, STARTING, partial_path};
use crate::LiveError;
use crate::tuning::TuneError;

/// A recording held in `running` until this drops.
struct Held<'a>(&'a Recordings, Uuid);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.0.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&self.1);
    }
}

/// How late a recording may start before what it missed counts.
const LATE_AFTER: i64 = 60_000;

/// What's read of a recording's end when it's taken up again: a second or so
/// of the largest channels, and more of others.
const END_READ: u64 = 8 << 20;

/// The longest name of one folder or file written.
const NAME_AT_MOST: usize = 120;

/// What became of an import, with the recordings sharing it that were
/// written recorded with it, and their profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Imported {
    /// Recorded, with those sharing it.
    Recorded(Vec<(Uuid, Uuid)>),
    /// Deleted meanwhile: those sharing it have it, recorded.
    Shared(Vec<(Uuid, Uuid)>),
    /// Deleted meanwhile, shared by none: nothing of it stays.
    Gone,
}

/// A recording to make, as its task reads it.
struct Job {
    id: Uuid,
    profile: Uuid,
    channel: Uuid,
    stop: i64,
    incomplete: bool,
}

impl Recordings {
    /// Starts the recordings whose time came, and takes up those a stop
    /// left under way.
    pub(super) async fn start_due(&self) -> Result<(), LiveError> {
        let inner = &self.0;
        let now = inner.live.now();
        let due = sqlx::query!(
            r#"SELECT id AS "id: Uuid", profile_id AS "profile: Uuid", channel_id AS "channel: Uuid", start, stop, incomplete,
                      want_id AS "want: Uuid", state, path
               FROM live_recordings
               WHERE (state = 'scheduled' AND shares IS NULL AND start <= ?1 AND stop > ?1) OR state = 'recording'"#,
            now
        )
        .fetch_all(inner.live.0.db.read())
        .await?;
        let folder = inner.folder().await?;
        for d in due {
            if inner.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(&d.id) {
                continue;
            }
            // Taken up after a stop, into the file it began (whatever the
            // folder is now): what it missed meanwhile is missing.
            let resumed = d.state == "recording";
            // Started late (a conflict cleared, the server was off): what
            // aired before is missing too.
            let late = resumed || now - d.start > LATE_AFTER;
            let path = match (&d.path, resumed) {
                (Some(path), true) => PathBuf::from(path),
                _ => partial_path(&folder, d.id),
            };
            let path_s = path.to_string_lossy().into_owned();
            // Held, starting, before it's marked under way, so a delete
            // meanwhile stops it rather than missing it. The delete reads it
            // as it writes its cancel: finding it starting, it swaps in
            // CANCELED and leaves the cleaning up to this side, which sees
            // that as it starts the task, or as it lets go.
            let stop = Arc::new(AtomicU8::new(STARTING));
            inner.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(d.id, stop.clone());
            let let_go = || {
                // A delete met it starting: what it was to clean up, this
                // does, still holding it meanwhile, as a task does.
                if stop.load(Ordering::SeqCst) == CANCELED {
                    let recordings = self.clone();
                    let (id, profile, path) = (d.id, d.profile, resumed.then(|| path.clone()));
                    tokio::spawn(async move {
                        // Let go however it ends, a panic or a cancel among them.
                        let _held = Held(&recordings, id);
                        recordings.canceled_unstarted(id, profile, path).await;
                    });
                } else {
                    inner.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&d.id);
                }
            };
            // Only one still waiting, or under way: the schedule or a
            // delete may have changed it since it was read.
            let mut tx = match inner.live.0.db.write().await {
                Ok(tx) => tx,
                Err(err) => {
                    let_go();
                    return Err(err.into());
                }
            };
            let started = sqlx::query!(
                "UPDATE live_recordings SET state = 'recording', started = COALESCE(started, ?2),
                     path = COALESCE(path, ?3), incomplete = incomplete OR ?4
                 WHERE id = ?1 AND (state = 'recording' OR (state = 'scheduled' AND shares IS NULL))",
                d.id,
                now,
                path_s,
                late
            )
            .execute(&mut *tx)
            .await;
            let started = match started {
                Ok(done) => tx.commit().await.map(|()| done.rows_affected()),
                Err(err) => Err(err),
            };
            match started {
                Ok(0) => {
                    let_go();
                    continue;
                }
                Ok(_) => {}
                Err(err) => {
                    let_go();
                    return Err(err.into());
                }
            }
            // Under way now, unless a delete came meanwhile: then the task
            // starts only to stop at once, dropping its file, and it isn't
            // said to record.
            let going = stop.compare_exchange(STARTING, GOING, Ordering::SeqCst, Ordering::SeqCst).is_ok();
            if going
                && let Some(want) = d.want
                && let Err(err) = inner.catalog.change_want(want, "recording", None, None).await
            {
                tracing::warn!("a recording's want can't be changed: {err}");
            }
            if going && !resumed {
                inner.changed(d.id, d.profile, RecordingState::Recording);
            }
            let job = Job {
                id: d.id,
                profile: d.profile,
                channel: d.channel,
                stop: d.stop,
                incomplete: late || d.incomplete != 0,
            };
            let recordings = self.clone();
            tokio::spawn(async move {
                // Let go however it ends, a panic among them.
                let _held = Held(&recordings, job.id);
                recordings.record(job, path, stop).await;
            });
        }
        Ok(())
    }

    /// Records `job` into `path` until its airing ends or it's stopped.
    async fn record(&self, job: Job, path: PathBuf, stop: Arc<AtomicU8>) {
        let inner = &self.0;
        let mut file = match open_append(&path).await {
            Ok(file) => file,
            Err(err) => {
                tracing::error!(recording = %job.id, "a recording's file can't be written: {err}");
                self.end(&job, &path, &stop, false, Some("folder")).await;
                return;
            }
        };
        // A tuner's stream runs on, but another's, after every feed failed or
        // the server stopped, has times of its own.
        let mut times = times_of(&path).await;
        let mut incomplete = job.incomplete;
        let mut reason: Option<&'static str> = None;
        let mut claim: Option<crate::tuning::Recording> = None;
        let mut tried: Option<Duration> = None;
        let mut first = true;
        loop {
            match stop.load(Ordering::SeqCst) {
                GOING => {}
                CANCELED => break,
                _ => {
                    // The server stops: the file stays, to be taken up.
                    let _ = file.flush().await;
                    return;
                }
            }
            if inner.live.now() >= job.stop {
                break;
            }
            if claim.is_none() {
                let elapsed = inner.live.0.context.clock().elapsed();
                if tried.is_none_or(|t| elapsed.saturating_sub(t) >= inner.timings.retry) {
                    tried = Some(elapsed);
                    match inner.tuning.record(job.channel).await {
                        Ok(c) => {
                            claim = Some(c);
                            times.new_stream();
                            reason = None;
                        }
                        Err(TuneError::NotFound) => {
                            reason = Some("channel_gone");
                            break;
                        }
                        Err(err) => {
                            tracing::warn!(recording = %job.id, "a recording can't have its channel: {err}");
                            reason = Some(match err {
                                TuneError::NoConnectionFree(_) => "no_connection",
                                _ => "offline",
                            });
                            incomplete = true;
                        }
                    }
                    if first && claim.is_none() {
                        incomplete = true;
                    }
                    first = false;
                }
            }
            match claim.as_mut() {
                Some(c) => {
                    tokio::select! {
                        next = c.next() => match next {
                            Some(Ok(bytes)) => {
                                if let Err(err) = file.write_all(&times.follow_on(&bytes)).await {
                                    tracing::error!(recording = %job.id, "a recording can't be written: {err}");
                                    reason = Some("folder");
                                    break;
                                }
                            }
                            // Every feed failed: tried again after a while.
                            Some(Err(_)) | None => {
                                claim = None;
                                incomplete = true;
                                reason = Some("offline");
                                tried = Some(inner.live.0.context.clock().elapsed());
                            }
                        },
                        () = tokio::time::sleep(inner.timings.poll) => {}
                    }
                }
                None => tokio::time::sleep(inner.timings.poll).await,
            }
        }
        drop(claim);
        let _ = file.flush().await;
        drop(file);
        self.end(&job, &path, &stop, incomplete, reason).await;
    }

    /// A recording a delete canceled as a tick was taking it up, which
    /// then didn't: its file (one a stop left, to be taken up) and want go.
    async fn canceled_unstarted(&self, id: Uuid, profile: Uuid, path: Option<PathBuf>) {
        if let Some(path) = path {
            let _ = tokio::fs::remove_file(&path).await;
        }
        let job = Job { id, profile, channel: Uuid::nil(), stop: 0, incomplete: false };
        self.canceled(&job).await;
    }

    async fn canceled(&self, job: &Job) {
        let inner = &self.0;
        // Written by the delete already, unless it came as the server
        // stopped; never over another end. Deleted again meanwhile, it's
        // said deleted already: not canceled after.
        let canceled = inner.cancel_recording(job.id).await.unwrap_or_else(|err| {
            tracing::error!("a canceled recording can't be written: {err}");
            // Its delete dropped the want.
            Some(Canceled { want: None, path: None })
        });
        if let Some(canceled) = canceled {
            if let Some(want) = canceled.want {
                let _ = inner.catalog.drop_want(want).await;
            }
            inner.changed(job.id, job.profile, RecordingState::Canceled);
        }
        // Those that shared it record without it.
        self.reschedule_soon();
    }

    /// The airing ended: what was written is imported, or the recording
    /// failed.
    async fn end(&self, job: &Job, path: &Path, stop: &AtomicU8, incomplete: bool, reason: Option<&'static str>) {
        let inner = &self.0;
        // From here on it has ended, and a stop is refused; unless one came
        // first: then nothing's imported.
        if stop.try_update(Ordering::SeqCst, Ordering::SeqCst, |s| (s != CANCELED).then_some(ENDED)).is_err() {
            let _ = tokio::fs::remove_file(path).await;
            self.canceled(job).await;
            return;
        }
        let size = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
        let why = if size == 0 {
            let _ = tokio::fs::remove_file(path).await;
            reason.unwrap_or("no_data")
        } else {
            match self.import(job.id, path, incomplete).await {
                Ok(Imported::Recorded(sharing)) => {
                    inner.changed_copy(job.id, job.profile, RecordingState::Recorded).await;
                    inner.recorded(&sharing).await;
                    inner.keep_of(job.id).await;
                    return;
                }
                // Deleted while it was imported: those sharing it keep it.
                Ok(Imported::Shared(sharing)) => {
                    inner.recorded(&sharing).await;
                    self.canceled(job).await;
                    return;
                }
                // Deleted while it was imported: nothing of it stays.
                Ok(Imported::Gone) => {
                    self.canceled(job).await;
                    return;
                }
                Err(err) => {
                    // What it wrote stays where it was written, for its
                    // owner to keep or delete.
                    tracing::error!(recording = %job.id, "a recording can't be imported, so it stays in {}: {err}", path.display());
                    "import"
                }
            }
        };
        let kept = (why == "import").then(|| path.to_string_lossy().into_owned());
        let sharing = match self.failed(job.id, why, kept.as_deref()).await {
            Ok(Some(sharing)) => sharing,
            // Deleted as it ended: what it wrote goes with it.
            Ok(None) => {
                if kept.is_some() {
                    let _ = tokio::fs::remove_file(path).await;
                }
                self.canceled(job).await;
                return;
            }
            Err(err) => {
                tracing::error!("a failed recording can't be written: {err}");
                Vec::new()
            }
        };
        inner.changed(job.id, job.profile, RecordingState::Failed);
        for (other, profile) in sharing {
            inner.changed(other, profile, RecordingState::Failed);
        }
    }

    /// Marks `id` failed, and those sharing it, answered with their
    /// profiles; `None` when it was deleted meanwhile.
    async fn failed(&self, id: Uuid, why: &str, kept: Option<&str>) -> Result<Option<Vec<(Uuid, Uuid)>>, LiveError> {
        let inner = &self.0;
        let mut tx = inner.live.0.db.write().await?;
        let now = inner.live.now();
        let own = sqlx::query!(
            "UPDATE live_recordings SET state = 'failed', reason = ?2, ended = ?3, path = ?4
             WHERE id = ?1 AND state = 'recording'",
            id,
            why,
            now,
            kept
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if own == 0 {
            return Ok(None);
        }
        let sharing: Vec<(Uuid, Uuid)> = sqlx::query!(
            r#"UPDATE live_recordings SET state = 'failed', reason = ?2, ended = ?3, path = NULL
               WHERE shares = ?1 AND state = 'scheduled'
               RETURNING id AS "id: Uuid", profile_id AS "profile: Uuid""#,
            id,
            why,
            now
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|r| (r.id, r.profile))
        .collect();
        tx.commit().await?;
        let wants: Vec<Option<Uuid>> = sqlx::query_scalar!(
            r#"SELECT want_id AS "w: Uuid" FROM live_recordings WHERE id = ?1 OR (shares = ?1 AND state = 'failed')"#,
            id
        )
        .fetch_all(inner.live.0.db.read())
        .await?;
        for want in wants.into_iter().flatten() {
            let _ = inner.catalog.change_want(want, "missed", Some(why), None).await;
        }
        Ok(Some(sharing))
    }

    /// Moves the finished file into its library's folder and adds it as a
    /// copy of its work, for it and those sharing it; unless it was deleted
    /// meanwhile: then only for those sharing it, if any.
    async fn import(&self, id: Uuid, partial: &Path, incomplete: bool) -> Result<Imported, LiveError> {
        let inner = &self.0;
        let r = sqlx::query!(
            r#"SELECT library_id AS "library: Uuid", work_id AS "work: Uuid", title, subtitle, season, episode, year,
                      program_start, rule_id AS "rule: Uuid", profile_id AS "profile: Uuid", description
               FROM live_recordings WHERE id = ?1"#,
            id
        )
        .fetch_one(inner.live.0.db.read())
        .await?;
        let detail = inner.catalog.library(r.library).await?.ok_or(LiveError::NotFound("library"))?;
        let movie = detail.library.kind == "movies";
        // Its work, unless it went meanwhile (a show's refresh, a merge).
        let known = match r.work {
            Some(work) if inner.catalog.work_exists(work).await? => Some(work),
            _ => None,
        };
        let (work, made_want) = match known {
            Some(work) => (work, None),
            None => {
                // The want wasn't made when it was scheduled: its work now.
                let zone = inner.live.0.context.zone();
                let guess = guess_of(
                    &r.title,
                    r.subtitle.as_deref(),
                    r.season,
                    r.episode,
                    r.year,
                    r.program_start,
                    movie,
                    &zone,
                );
                let new = catalog::NewWant {
                    work: None,
                    guess: &guess,
                    summary: r.description.as_deref(),
                    library: r.library,
                    reason: "recording",
                    rule: r.rule,
                    by: Some(r.profile),
                    until: None,
                };
                let made = inner.catalog.want(&new).await?;
                (made.work, Some(made))
            }
        };
        let folder = inner.folder().await?;
        let root_dir = folder.join(r.library.to_string());
        let zone = inner.live.0.context.zone();
        let relative =
            file_name(&r.title, r.subtitle.as_deref(), r.season, r.episode, r.year, r.program_start, movie, &zone);
        // Named and moved one at a time, so two never take one name.
        let naming = inner.importing.lock().await;
        let (relative, target) = free_path(&root_dir, &relative).await?;
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        // Moved where it can be; copied from another disk (the folder
        // changed while it recorded).
        if tokio::fs::rename(partial, &target).await.is_err() {
            tokio::fs::copy(partial, &target).await?;
            tokio::fs::remove_file(partial).await?;
        }
        drop(naming);
        // Once moved, a failure takes the file back out of the library's
        // folder: nothing would keep it.
        let added: Result<(Uuid, Imported), LiveError> = async {
            let connection = sources_local::this_computer(inner.live.connections())
                .await
                .map_err(|err| LiveError::Provider(format!("live.local: {err}")))?;
            let backend = inner
                .live
                .connections()
                .get(connection)
                .and_then(|c| sources_api::source_of(c.as_ref()))
                .ok_or_else(|| LiveError::Provider("live.local".into()))?;
            let root = backend
                .root(&root_dir.to_string_lossy())
                .map_err(|err| LiveError::Provider(format!("live.local: {err}")))?;
            let (location, new) =
                inner.catalog.location_at(r.library, connection, &root).await?.ok_or(LiveError::NotFound("library"))?;
            if new {
                // It stays, whatever comes of this import.
                let _ = inner.changes.send(super::RecordingChange::Folder { library: r.library });
            }
            let source = backend.at(&root).map_err(|err| LiveError::Provider(format!("live.local: {err}")))?;
            let source_path =
                SourcePath::new(relative.clone()).map_err(|err| LiveError::Provider(format!("live.local: {err}")))?;
            let entry = source
                .stat(&source_path)
                .await
                .map_err(|err| LiveError::Provider(format!("live.local: {err}")))?
                .ok_or(LiveError::NotFound("file"))?;
            let fingerprint = fingerprint(&target, entry.size).await.ok();
            let facts = FileFacts {
                path: entry.path.as_str().to_owned(),
                size: i64::try_from(entry.size).unwrap_or(i64::MAX),
                modified: entry.modified,
                version: entry.version,
                fingerprint,
            };
            let target_s = target.to_string_lossy().into_owned();
            let now = inner.live.now();
            let held = inner.final_writes.read().await;
            let mut tx = inner.live.0.db.write().await?;
            let copy = inner.catalog.add_recorded_copy(&mut tx, location, &facts, work).await?;
            // Only while it's still under way: a delete meanwhile wrote it
            // canceled, and that stays, the copy undone with this.
            let written = sqlx::query!(
                "UPDATE live_recordings SET state = 'recorded', reason = NULL, ended = ?2, path = ?3, size = ?4, copy_id = ?5,
                     work_id = ?6, incomplete = incomplete OR ?7
                 WHERE id = ?1 AND state = 'recording'",
                id,
                now,
                target_s,
                facts.size,
                copy,
                work,
                incomplete
            )
            .execute(&mut *tx)
            .await?
            .rows_affected();
            let sharing: Vec<(Uuid, Uuid)> = sqlx::query!(
                r#"UPDATE live_recordings SET state = 'recorded', reason = NULL, ended = ?2, size = ?3, copy_id = ?4,
                       path = ?5, work_id = ?6, incomplete = incomplete OR ?7
                   WHERE shares = ?1 AND state = 'scheduled'
                   RETURNING id AS "id: Uuid", profile_id AS "profile: Uuid""#,
                id,
                now,
                facts.size,
                copy,
                target_s,
                work,
                incomplete
            )
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(|r| (r.id, r.profile))
            .collect();
            let imported = match (written, sharing.is_empty()) {
                (0, true) => return Ok((location, Imported::Gone)),
                (0, false) => Imported::Shared(sharing),
                _ => Imported::Recorded(sharing),
            };
            tx.commit().await?;
            drop(held);
            inner.copies_changed(inner.holding(work).await.unwrap_or_else(|| vec![r.library]));
            Ok((location, imported))
        }
        .await;
        let (location, imported) = match added {
            Ok((_, Imported::Gone)) => {
                // Not while another import names its file there.
                let naming = inner.importing.lock().await;
                if let Err(err) = tokio::fs::remove_file(&target).await {
                    tracing::warn!("a recording deleted as it was imported stays at {}: {err}", target.display());
                }
                remove_empty(&root_dir, &target).await;
                drop(naming);
                // Its want goes, and its work where the want made it.
                if let Some(made) = made_want
                    && let Err(err) = inner.catalog.undo_want(made.want, &made.made).await
                {
                    tracing::warn!("a recording deleted as it was imported leaves its want: {err}");
                }
                return Ok(Imported::Gone);
            }
            Ok(done) => done,
            Err(err) => {
                // Back where it was written, so it isn't lost.
                if tokio::fs::rename(&target, partial).await.is_err() {
                    tracing::warn!("a recording that can't be imported stays at {}", target.display());
                }
                return Err(err);
            }
        };
        // It's probed to play, and its work matched where it's new.
        if let Some(jobs) = &inner.jobs {
            let location = location.to_string();
            if let Err(err) = jobs.queue(playback::PROBE, &location, jobs::Class::New, false).await {
                tracing::warn!("a recording's probe can't be queued: {err}");
            }
            if let Err(err) = metadata::queue(jobs, r.library, jobs::Class::New).await {
                tracing::warn!("a recording's match can't be queued: {err}");
            }
        }
        Ok(imported)
    }
}

impl Inner {
    /// Tells of `sharing` recorded, and applies their rules' keeping.
    async fn recorded(&self, sharing: &[(Uuid, Uuid)]) {
        for &(other, profile) in sharing {
            self.changed_copy(other, profile, RecordingState::Recorded).await;
            self.keep_of(other).await;
        }
    }

    /// The libraries that hold `work`; none when they can't be read.
    async fn holding(&self, work: Uuid) -> Option<Vec<Uuid>> {
        match self.catalog.libraries_holding(&[work]).await {
            Ok(holding) => Some(holding.libraries),
            Err(err) => {
                tracing::warn!(%work, "the libraries of a recording's title can't be read: {err}");
                None
            }
        }
    }

    /// Tells that a copy of a title in `libraries` came or went.
    fn copies_changed(&self, libraries: Vec<Uuid>) {
        if !libraries.is_empty() {
            let _ = self.changes.send(super::RecordingChange::Copies { libraries });
        }
    }

    /// Applies the keeping of recording `id`'s rule.
    async fn keep_of(&self, id: Uuid) {
        if let Ok(Some(rule)) = self.rule_of(id).await
            && let Err(err) = self.keep(rule).await
        {
            tracing::warn!("a rule's recordings can't be kept as it says: {err}");
        }
    }

    async fn rule_of(&self, id: Uuid) -> Result<Option<Uuid>, LiveError> {
        Ok(sqlx::query_scalar!(r#"SELECT rule_id AS "r: Uuid" FROM live_recordings WHERE id = ?1"#, id)
            .fetch_optional(self.live.0.db.read())
            .await?
            .flatten())
    }

    /// Applies rule `rule`'s keeping: beyond the latest n, or what its
    /// profile watched, is deleted.
    pub(super) async fn keep(&self, rule: Uuid) -> Result<(), LiveError> {
        let Some(r) = sqlx::query!(
            r#"SELECT profile_id AS "profile: Uuid", keep, keep_count FROM live_rules WHERE id = ?1"#,
            rule
        )
        .fetch_optional(self.live.0.db.read())
        .await?
        else {
            return Ok(());
        };
        let recorded = sqlx::query!(
            r#"SELECT id AS "id: Uuid", work_id AS "work: Uuid" FROM live_recordings
               WHERE rule_id = ?1 AND state = 'recorded' ORDER BY program_start DESC, id DESC"#,
            rule
        )
        .fetch_all(self.live.0.db.read())
        .await?;
        let gone: Vec<Uuid> = match Keep::parse(&r.keep) {
            Keep::All => Vec::new(),
            Keep::Latest => {
                let n = usize::try_from(r.keep_count.unwrap_or(i64::MAX)).unwrap_or(usize::MAX);
                recorded.iter().skip(n).map(|x| x.id).collect()
            }
            Keep::Watched => {
                let works: Vec<Uuid> = recorded.iter().filter_map(|x| x.work).collect();
                let watched = self.catalog.watched_of(r.profile, &works).await?;
                recorded.iter().filter(|x| x.work.is_some_and(|w| watched.contains(&w))).map(|x| x.id).collect()
            }
        };
        for id in gone {
            self.delete_recorded(id).await?;
        }
        Ok(())
    }

    /// Applies every rule's keeping: what's watched since goes, and what
    /// couldn't be deleted before.
    pub(super) async fn keep_every(&self) -> Result<(), LiveError> {
        let rules: Vec<Uuid> = sqlx::query_scalar!(r#"SELECT id AS "id: Uuid" FROM live_rules WHERE keep <> 'all'"#)
            .fetch_all(self.live.0.db.read())
            .await?;
        // One that can't holds up no other, nor the round.
        for rule in rules {
            if let Err(err) = self.keep(rule).await {
                tracing::warn!("a rule's recordings can't be kept as it says: {err}");
            }
        }
        Ok(())
    }

    /// Deletes a recording that ended: its copy and file go, unless
    /// another recording shares them; it stays as deleted, so its rule
    /// doesn't record the program again.
    pub(super) async fn delete_recorded(&self, id: Uuid) -> Result<(), LiveError> {
        let Some(r) = sqlx::query!(r#"SELECT want_id AS "want: Uuid", state FROM live_recordings WHERE id = ?1"#, id)
            .fetch_optional(self.live.0.db.read())
            .await?
        else {
            return Ok(());
        };
        if r.state != "recorded"
            && let Some(want) = r.want
        {
            let _ = self.catalog.drop_want(want).await;
        }
        let mut tx = self.live.0.db.write().await?;
        // Read again in the write, so of two deletes of it at once, the
        // later finds it gone and touches no file.
        let Some(r) = sqlx::query!(
            r#"SELECT copy_id AS "copy: Uuid", path, profile_id AS "profile: Uuid", state
               FROM live_recordings WHERE id = ?1 AND state != 'deleted'"#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?
        else {
            return Ok(());
        };
        // Its work as written, after any merge meanwhile.
        let work = sqlx::query_scalar!(
            r#"UPDATE live_recordings SET state = 'deleted', copy_id = NULL, path = NULL WHERE id = ?1
               RETURNING work_id AS "work: Uuid""#,
            id
        )
        .fetch_optional(&mut *tx)
        .await?
        .flatten();
        // Its copy goes with the last recording sharing it: counted in the
        // same write as this one's delete, so of two deleted at once, the
        // later sees the earlier's.
        let mut copy_of = None;
        if let Some(copy) = r.copy {
            let others = sqlx::query_scalar!(
                r#"SELECT COUNT(*) AS "n!: i64" FROM live_recordings WHERE copy_id = ?1 AND state = 'recorded'"#,
                copy
            )
            .fetch_one(&mut *tx)
            .await?;
            if others == 0 {
                copy_of = self.catalog.remove_recorded_copy(&mut tx, copy).await?;
            }
        }
        // As they're read until this is written: the title may go with its
        // copy. The copy's own work: a match chosen by hand may have moved it
        // from the one it was recorded as.
        let holding = match copy_of {
            Some(work) => self.holding(work).await.unwrap_or_default(),
            None => Vec::new(),
        };
        tx.commit().await?;
        // Told at once: nothing waited on between the write and this.
        self.changed_of(id, r.profile, RecordingState::Deleted, r.copy.map(|_| work));
        self.copies_changed(holding);
        // Only the file the import wrote, wherever the folder was then; or
        // a failed import's, kept for this.
        let written = copy_of.is_some() || (r.copy.is_none() && r.state == "failed");
        if written
            && let Some(path) = r.path.as_deref().map(PathBuf::from)
            && path.is_absolute()
            && path.extension().is_some_and(|e| e == "ts")
        {
            match tokio::fs::remove_file(&path).await {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => tracing::warn!("a deleted recording's file can't be removed: {err}"),
            }
        }
        Ok(())
    }
}

/// The folders `file` was in, up to `root`, that are empty now.
async fn remove_empty(root: &Path, file: &Path) {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || tokio::fs::remove_dir(d).await.is_err() {
            break;
        }
        dir = d.parent();
    }
}

async fn open_append(path: &Path) -> std::io::Result<tokio::fs::File> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::OpenOptions::new().create(true).append(true).open(path).await
}

/// The times of what `path` holds already, for more to follow on from. A file
/// that can't be read is written on all the same.
async fn times_of(path: &Path) -> Times {
    let mut end = Vec::new();
    let read = async {
        let mut file = tokio::fs::File::open(path).await?;
        let size = file.metadata().await?.len();
        file.seek(std::io::SeekFrom::Start(size.saturating_sub(END_READ))).await?;
        file.take(END_READ).read_to_end(&mut end).await
    };
    if let Err(err) = read.await {
        tracing::warn!("the end of a recording can't be read: {err}");
    }
    Times::after(&end)
}

/// A name made safe for one folder or file: no separators, nothing a
/// file system refuses, never `.` or `..`, not too long.
fn safe(name: &str) -> String {
    let cleaned: String =
        name.chars()
            .map(|c| {
                if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    ' '
                } else {
                    c
                }
            })
            .collect();
    let mut cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    cleaned = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_owned();
    let mut out: String = cleaned.chars().take(NAME_AT_MOST).collect();
    out = out.trim_end_matches(|c: char| c == '.' || c.is_whitespace()).to_owned();
    if out.is_empty() { "Recording".to_owned() } else { out }
}

/// Where a recording goes in its library's folder, as the scanner would
/// name it: `Show/Season 01/Show - S01E02 - Title.ts`, `Movie (1995)/Movie
/// (1995).ts`, or a show's airing by its day and time.
#[allow(clippy::too_many_arguments, reason = "what's kept of one program")]
fn file_name(
    title: &str,
    subtitle: Option<&str>,
    season: Option<i64>,
    episode: Option<i64>,
    year: Option<i64>,
    start: i64,
    movie: bool,
    zone: &context::Zone,
) -> String {
    let show = safe(title);
    if movie {
        let name = match year {
            Some(year) => safe(&format!("{title} ({year})")),
            None => show,
        };
        return format!("{name}/{name}.ts");
    }
    let sub = subtitle.map(safe).filter(|s| s != "Recording");
    match (season, episode) {
        (Some(s), Some(e)) => {
            let mut name = format!("{show} - S{s:02}E{e:02}");
            if let Some(sub) = sub {
                name = safe(&format!("{name} - {sub}"));
            }
            format!("{show}/Season {s:02}/{name}.ts")
        }
        _ => {
            let when = jiff::Timestamp::from_millisecond(start)
                .map(|t| t.to_zoned_datetime(zone.tz().clone()).strftime("%Y-%m-%d %H%M").to_string())
                .unwrap_or_default();
            let mut name = format!("{show} - {when}");
            if let Some(sub) = sub {
                name = safe(&format!("{name} - {sub}"));
            }
            format!("{show}/{name}.ts")
        }
    }
}

/// `relative` under `root`, or with " (2)" and on where a file is there.
async fn free_path(root: &Path, relative: &str) -> std::io::Result<(String, PathBuf)> {
    let (stem, ext) = relative.rsplit_once('.').unwrap_or((relative, "ts"));
    for n in 1..1000 {
        let candidate = if n == 1 { relative.to_owned() } else { format!("{stem} ({n}).{ext}") };
        let path = candidate.split('/').fold(root.to_path_buf(), |p, part| p.join(part));
        if !tokio::fs::try_exists(&path).await? {
            return Ok((candidate, path));
        }
    }
    Err(std::io::Error::other("too many recordings of one name"))
}

/// The OpenSubtitles hash, as the scanner's fingerprint reads it
/// (`scan`'s `fingerprint.rs`): the size plus every 64-bit little-endian
/// word of the first and last 64 KiB, wrapping, as 8 bytes big-endian.
async fn fingerprint(path: &Path, size: u64) -> std::io::Result<Vec<u8>> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    const CHUNK: u64 = 64 * 1024;
    let mut file = tokio::fs::File::open(path).await?;
    let mut head = vec![0u8; usize::try_from(CHUNK.min(size)).unwrap_or(0)];
    file.read_exact(&mut head).await?;
    let tail_start = size.saturating_sub(CHUNK);
    file.seek(std::io::SeekFrom::Start(tail_start)).await?;
    let mut tail = vec![0u8; usize::try_from(size - tail_start).unwrap_or(0)];
    file.read_exact(&mut tail).await?;
    let mut hash = size;
    for chunk in [&head, &tail] {
        for word in chunk.chunks(8) {
            let mut bytes = [0_u8; 8];
            bytes[..word.len()].copy_from_slice(word);
            hash = hash.wrapping_add(u64::from_le_bytes(bytes));
        }
    }
    Ok(hash.to_be_bytes().to_vec())
}

/// What the catalog finds or makes a recording's work by, from what it
/// kept of its program.
#[allow(clippy::too_many_arguments, reason = "what's kept of one program")]
fn guess_of(
    title: &str,
    subtitle: Option<&str>,
    season: Option<i64>,
    episode: Option<i64>,
    year: Option<i64>,
    start: i64,
    movie: bool,
    zone: &context::Zone,
) -> catalog::Guess {
    let row = super::programs::AiringRow {
        channel: Uuid::nil(),
        channel_name: String::new(),
        group: None,
        start,
        stop: start,
        title: title.to_owned(),
        subtitle: subtitle.map(str::to_owned),
        description: None,
        categories: if movie { vec!["Movie".to_owned()] } else { Vec::new() },
        season,
        episode,
        year,
        series_id: None,
        episode_id: None,
        original_air_date: None,
        new: false,
        work: None,
    };
    row.guess(zone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_and_as_the_scanner_reads_them() {
        let utc = context::Zone::utc();
        let file_name = |t, s, se, ep, y, at, m| file_name(t, s, se, ep, y, at, m, &utc);
        assert_eq!(
            file_name("Doctor Who", Some("Rose"), Some(1), Some(1), None, 0, false),
            "Doctor Who/Season 01/Doctor Who - S01E01 - Rose.ts"
        );
        assert_eq!(file_name("Heat", None, None, None, Some(1995), 0, true), "Heat (1995)/Heat (1995).ts");
        assert_eq!(file_name("../..", None, None, None, None, 0, true), "Recording/Recording.ts");
        assert_eq!(
            file_name("News: at 6/7", None, None, None, None, 0, false),
            "News at 6 7/News at 6 7 - 1970-01-01 0000.ts"
        );
        assert_eq!(safe("a\0b"), "a b");
    }
}
