//! One server copy per conversion. The writer publishes only flushed bytes.
//! Readers hold neither a file handle nor a buffer between calls.

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use jobs::{BoxFuture, Class, JobCx};
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::oneshot;
use transcoder_api::{ConversionState, ConversionStatus, StreamKind};
use uuid::Uuid;

use super::convert::Chunks;
use super::{
    DOWNLOADS, Decodes, DownloadError, Downloads, FilePlan, PER_PROFILE, Size, State, copies, find_or_make_file,
    held_in, left_ms, parse_words,
};
use crate::Transcoder;

const PIECE: usize = 256 * 1024;
const QUIET: Duration = Duration::from_secs(120);

pub(super) struct Prefix {
    attempt: Uuid,
    bytes: u64,
    hashes: Vec<String>,
}

impl Downloads {
    fn part(&self, attempt: Uuid) -> PathBuf {
        super::convert::part(&self.file_path(attempt))
    }
}

pub(super) enum Taken {
    Complete,
    Repoll,
}

/// A new server attempt even when a retry finds the same remote file.
pub(super) struct Transfer<'a> {
    downloads: &'a Downloads,
    file: Uuid,
    attempt: Uuid,
    remote: Option<String>,
    out: Option<File>,
    chunks: Chunks,
}

impl<'a> Transfer<'a> {
    pub(super) fn new(downloads: &'a Downloads, file: Uuid) -> Self {
        Self {
            downloads,
            file,
            attempt: downloads.inner.playback.context().new_id(),
            remote: None,
            out: None,
            chunks: Chunks::default(),
        }
    }

    pub(super) fn bytes(&self) -> u64 {
        self.chunks.bytes
    }

    pub(super) fn changed(&self, status: &ConversionStatus) -> bool {
        self.out.is_some() && self.remote != status.attempt
    }

    pub(super) fn reset(&mut self) {
        *self = Self::new(self.downloads, self.file);
    }

    pub(super) async fn take(
        &mut self,
        job: &JobCx,
        transcoder: &Transcoder,
        status: &ConversionStatus,
        end: u64,
    ) -> io::Result<Taken> {
        let start = self.bytes();
        let ask = async {
            match &status.attempt {
                Some(attempt) => transcoder.conversion_prefix(&status.id, attempt, start, end).await,
                None if start == 0 && status.state == ConversionState::Done => {
                    transcoder.conversion_file(&status.id).await
                }
                None => Err(crate::TranscoderError::CutShort),
            }
        };
        let mut response = match tokio::time::timeout(QUIET, ask).await? {
            Ok(response) => response,
            Err(crate::TranscoderError::Refused { status: 404 | 409, .. }) => {
                return Ok(Taken::Repoll);
            }
            Err(err) => return Err(io::Error::other(err)),
        };
        if response.status() != reqwest::StatusCode::OK || response.content_length() != Some(end - start) {
            return Err(io::Error::other("unexpected conversion response"));
        }
        let downloads = self.downloads;
        let out = match &mut self.out {
            Some(out) => out,
            slot @ None => {
                tokio::fs::create_dir_all(&downloads.inner.folder).await?;
                let file = File::create_new(downloads.part(self.attempt)).await?;
                self.remote.clone_from(&status.attempt);
                slot.insert(file)
            }
        };
        while let Some(piece) =
            tokio::time::timeout(QUIET, response.chunk()).await?.map_err(|err| io::Error::other(err.without_url()))?
        {
            if piece.len() as u64 > end - self.chunks.bytes {
                return Err(io::Error::other("conversion response too long"));
            }
            out.write_all(&piece).await?;
            let mut chunks = std::mem::take(&mut self.chunks);
            self.chunks = job
                .cpu()
                .run(move || {
                    chunks.add(&piece);
                    chunks
                })
                .await
                .map_err(io::Error::other)?;
            out.flush().await?;
            let mut growing = downloads.inner.growing.write().unwrap_or_else(PoisonError::into_inner);
            let prefix = growing.entry(self.file).or_insert_with(|| Prefix {
                attempt: self.attempt,
                bytes: 0,
                hashes: Vec::new(),
            });
            prefix.bytes = self.chunks.bytes;
            prefix.hashes.extend_from_slice(&self.chunks.done[prefix.hashes.len()..]);
        }
        if self.bytes() != end {
            return Err(io::Error::other("conversion response cut short"));
        }
        Ok(Taken::Complete)
    }

    pub(super) async fn finish(&mut self) -> io::Result<(Uuid, u64, Vec<String>)> {
        let Some(out) = &self.out else { return Err(io::Error::other("empty conversion")) };
        out.sync_all().await?;
        if out.metadata().await?.len() != self.bytes() {
            return Err(io::Error::other("conversion length changed before completion"));
        }
        tokio::fs::rename(self.downloads.part(self.attempt), self.downloads.file_path(self.file)).await?;
        self.out.take();
        let (bytes, hashes) = std::mem::take(&mut self.chunks).finish();
        Ok((self.attempt, bytes, hashes))
    }
}

impl Drop for Transfer<'_> {
    fn drop(&mut self) {
        self.downloads.inner.growing.write().unwrap_or_else(PoisonError::into_inner).remove(&self.file);
        if let (Some(out), Ok(runtime)) = (self.out.take(), tokio::runtime::Handle::try_current()) {
            let path = self.downloads.part(self.attempt);
            runtime.spawn(async move {
                drop(out);
                let _ = tokio::fs::remove_file(path).await;
            });
        }
    }
}

/// The adapter checks the live credential against this exact account,
/// profile and device (and request, if applicable). Never share this
/// callback or any credential with the conversion or another reader.
#[derive(Clone)]
pub struct ReaderAccess {
    pub account: Uuid,
    pub profile: Uuid,
    pub device: Uuid,
    pub seer: limits::Seer,
    pub valid: Arc<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>,
}

impl ReaderAccess {
    // The app may be the only allowed device (#492, decision 389).
    // A browser still needs a matching download on a collecting device.
    async fn check(&self) -> Result<catalog::Access, DownloadError> {
        if !(self.valid)().await {
            return Err(DownloadError::NotFound);
        }
        let effective = self.seer.effective(self.profile, false).await.map_err(|_| DownloadError::NotFound)?;
        if !effective.playing.downloads || !effective.playing.conversion || !effective.downloading.to(self.device) {
            return Err(DownloadError::NotFound);
        }
        Ok(effective.access)
    }
}

/// H.264 SDR and AAC (up to two channels) in MP4, without a burn.
/// The adapter rejects incompatible settings before requesting it.
#[derive(Clone, Copy)]
pub struct Output {
    pub work: Uuid,
    pub copy: Uuid,
    pub encoding: Encoding,
    /// Absolute stream index. None only for a silent source.
    pub audio: Option<i64>,
}

#[derive(Clone, Copy)]
pub enum Encoding {
    Ladder(Size),
    Budget(Budget),
}

/// A width ceiling instead of the ladder's bounding box. The rates
/// are encoder targets, in decimal kbit/s.
#[derive(Clone, Copy)]
pub struct Budget {
    pub max_width: u32,
    pub video_kbps: u32,
    pub audio_kbps: u32,
}

impl Budget {
    fn valid(self) -> bool {
        (2..=1920).contains(&self.max_width)
            && self.max_width.is_multiple_of(2)
            && (300..=8000).contains(&self.video_kbps)
            && (64..=192).contains(&self.audio_kbps)
    }

    /// Activity groups by the smallest ladder size that covers this
    /// width. Only the exact key below selects the file or encoder.
    fn category(self) -> Size {
        Size::LADDER.into_iter().rev().find(|s| s.width().is_some_and(|w| w >= self.max_width)).unwrap_or(Size::P1080)
    }

    fn from_key(key: &str) -> Option<Self> {
        let mut parts = key.strip_prefix("mp4:")?.split(':');
        let budget = Self {
            max_width: parts.next()?.parse().ok()?,
            video_kbps: parts.next()?.parse().ok()?,
            audio_kbps: parts.next()?.parse().ok()?,
        };
        (parts.next().is_none() && budget.valid()).then_some(budget)
    }
}

impl FilePlan {
    pub(super) fn key(&self) -> String {
        match self.budget {
            Some(b) => format!("mp4:{}:{}:{}", b.max_width, b.video_kbps, b.audio_kbps),
            None => self.size.as_str().to_owned(),
        }
    }
}

pub(super) fn from_key(key: &str) -> Option<(Size, Option<Budget>)> {
    if let Some(size) = Size::of(key) {
        return Some((size, None));
    }
    let budget = Budget::from_key(key)?;
    Some((budget.category(), Some(budget)))
}

/// The manifest contains only full chunks until size is known.
#[derive(Debug)]
pub struct Manifest {
    pub state: State,
    pub progress: Option<f64>,
    pub left_ms: Option<i64>,
    /// First progress sample of this attempt, in Unix milliseconds.
    pub started: Option<i64>,
    pub attempt: Option<Uuid>,
    pub available: u64,
    pub hashes: Vec<String>,
    pub size: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error(transparent)]
    Access(#[from] DownloadError),
    #[error("download interrupted")]
    Interrupted,
    #[error("download read failed")]
    Read(#[from] io::Error),
}

#[derive(Clone)]
pub struct Observer {
    downloads: Downloads,
    access: ReaderAccess,
    id: Uuid,
    /// Present only for a connection's own request. A device's request
    /// outlives its readers.
    source: Option<String>,
    // Once the response has sent bytes, its observer and idle check
    // must stop with that attempt too.
    pinned: Arc<OnceLock<Uuid>>,
}

pub struct Reader {
    binding: Observer,
    lease: Option<oneshot::Sender<()>>,
    offset: u64,
    failed: bool,
}

impl Downloads {
    /// Join or enqueue an exact conversion for the requesting app. A NULL
    /// destination counts towards the profile's limit and appears in Activity
    /// but can't be collected, pushed, retried or canceled by a browser.
    pub async fn progressive(&self, access: ReaderAccess, output: Output) -> Result<Reader, DownloadError> {
        let reach = access.check().await?;
        let catalog = self.inner.playback.catalog();
        let work = catalog.work_to_play(&reach, output.work).await?.ok_or(DownloadError::NotFound)?;
        let copy = work.copies.iter().find(|c| c.id == output.copy).ok_or(DownloadError::NotFound)?;
        let decodes = Decodes::default();
        let candidate = copies::Candidate::of(&work, copy, decodes).map_err(DownloadError::NotOffered)?;
        let mut audio = candidate.media.streams.iter().filter(|s| s.kind == StreamKind::Audio);
        let matches = match output.audio {
            None => audio.next().is_none(),
            Some(index) => index >= 0 && audio.any(|s| s.index == index),
        };
        if !matches || self.at_an_address(&work).await?.contains(&copy.id) {
            return Err(DownloadError::NotOffered("output"));
        }
        let (size, budget) = match output.encoding {
            Encoding::Ladder(size) if size != Size::Original && candidate.made.makes(size) => (size, None),
            Encoding::Budget(b) if b.valid() => (b.category(), Some(b)),
            _ => return Err(DownloadError::NotOffered("output")),
        };
        let mut plan = FilePlan {
            copy: output.copy,
            size,
            budget,
            audio: output.audio.unwrap_or(-1),
            burned: -1,
            subtitles: Vec::new(),
            instead: size,
        };
        let now = self.now();
        let context = self.inner.playback.context();
        let id = context.new_id();
        let mut stale = Vec::new();
        let mut tx = self.db().write().await?;
        if held_in(&mut tx, access.profile).await? >= PER_PROFILE {
            return Err(DownloadError::LimitReached);
        }
        let (file, state) = find_or_make_file(&mut tx, context, &mut plan, decodes, now, &mut stale).await?;
        let source = sqlx::query_scalar!(
            r#"SELECT hex(p.file_id) || ':' || s.size || ':' || IFNULL(s.modified, '') AS "source!: String"
               FROM copy_parts p JOIN files s ON s.id = p.file_id
               JOIN download_files f ON f.copy_id = p.copy_id
               JOIN profiles r ON r.id = ?2 AND r.account_id = ?3
               JOIN accounts a ON a.id = r.account_id AND a.disabled = 0
               JOIN account_devices v ON v.account_id = a.id AND v.id = ?4 AND v.app IS NOT NULL
               WHERE f.id = ?1 AND (f.state = 'queued' OR f.source = hex(p.file_id) || ':' || s.size || ':' || IFNULL(s.modified, ''))"#,
            file, access.profile, access.account, access.device
        ).fetch_optional(&mut *tx).await?.ok_or(DownloadError::NotFound)?;
        let size = plan.key();
        let ready = (state == State::Ready).then_some(now);
        let name = state.as_str();
        sqlx::query!(
            "INSERT INTO downloads (id,account_id,profile_id,work_id,copy_id,size,audio,burned,file_id,state,asked,ready,ask_size,reader_device)
             VALUES (?1,?2,?3,?4,?5,?6,?7,-1,?8,?9,?10,?11,?6,?12)",
             id, access.account, access.profile, output.work, output.copy, size, plan.audio, file, name, now, ready, access.device
        ).execute(&mut *tx).await?;
        let binding = Observer { downloads: self.clone(), access, id, source: Some(source), pinned: Arc::default() };
        // Arm cleanup before awaiting commit: cancellation can race the
        // commit itself. The cleanup takes the writer after this transaction.
        let (lease, closed) = oneshot::channel();
        tokio::spawn(binding.clone().watch(closed));
        tx.commit().await?;
        self.remove_stale(stale).await;
        if state != State::Ready {
            let jobs = self.inner.jobs.get().ok_or(DownloadError::NotNow)?;
            jobs.queue(DOWNLOADS, &file.to_string(), Class::Waiting, true).await?;
            self.queue_next(binding.access.profile).await?;
        }
        Ok(Reader { binding, lease: Some(lease), offset: 0, failed: false })
    }

    /// Attach to an existing device download. The caller owns key issuance
    /// and validation and must include key expiry and sign-out in valid.
    pub async fn device_reader(&self, access: ReaderAccess, download: Uuid) -> Result<Reader, ReadError> {
        let binding = Observer { downloads: self.clone(), access, id: download, source: None, pinned: Arc::default() };
        binding.snapshot(false).await?;
        Ok(Reader { binding, lease: None, offset: 0, failed: false })
    }

    async fn detach(&self, id: Option<Uuid>) -> Result<(), db::DbError> {
        let mut tx = self.db().write().await?;
        let mut files = sqlx::query_scalar!(
            r#"DELETE FROM downloads WHERE reader_device IS NOT NULL AND (?1 IS NULL OR id = ?1)
               RETURNING file_id AS "file?: Uuid""#,
            id
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        files.sort_unstable();
        files.dedup();
        for file in files.into_iter().flatten() {
            self.release(file).await?;
        }
        Ok(())
    }

    pub(super) async fn disconnected(&self) -> Result<(), db::DbError> {
        self.detach(None).await
    }
}

#[derive(PartialEq, Eq)]
enum Inspect {
    Read,
    Progress,
    Manifest,
}

impl Observer {
    async fn watch(self, mut closed: oneshot::Receiver<()>) {
        // A stalled connection doesn't get to keep revoked work alive.
        tokio::select! {
            _ = &mut closed => {}
            () = async {
                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    if self.inspect(Inspect::Read).await.is_err() {
                        break;
                    }
                }
            } => {}
        }
        if let Err(err) = self.downloads.detach(Some(self.id)).await {
            tracing::warn!("couldn't release a download reader: {err}");
        }
    }

    pub async fn manifest(&self) -> Result<Manifest, ReadError> {
        Ok(self.inspect(Inspect::Manifest).await?.1)
    }

    /// Like manifest(), without fetching or copying chunk hashes.
    pub async fn progress(&self) -> Result<Manifest, ReadError> {
        Ok(self.inspect(Inspect::Progress).await?.1)
    }

    async fn inspect(&self, mode: Inspect) -> Result<(Uuid, Manifest), ReadError> {
        let hashes = mode == Inspect::Manifest;
        let mut current = self.snapshot(hashes).await?;
        // The first read can pin the response while an observer checks
        // access. A commit can also retire a prefix just after the query.
        let pinned = self.pinned.get().copied();
        if (pinned.is_some() && pinned != current.1.attempt)
            || (mode != Inspect::Read && current.1.state == State::Converting && current.1.attempt.is_none())
        {
            current = self.snapshot(hashes).await?;
        }
        let pinned = self.pinned.get().copied();
        if pinned.is_some() && pinned != current.1.attempt {
            return Err(ReadError::Interrupted);
        }
        Ok(current)
    }

    async fn snapshot(&self, hashes: bool) -> Result<(Uuid, Manifest), ReadError> {
        let access = self.access.check().await?;
        let downloads = &self.downloads;
        let transient = self.source.is_some();
        let row = sqlx::query!(
            r#"SELECT d.work_id AS "work!: Uuid", d.copy_id AS "copy!: Uuid",
                      f.id AS "file!: Uuid", f.state, f.progress, f.started, f.started_progress,
                      f.attempt AS "attempt?: Uuid", f.bytes, CASE WHEN ?6 THEN f.chunks END AS "chunks?: String",
                      f.source, hex(p.file_id) || ':' || s.size || ':' || IFNULL(s.modified, '') AS "current!: String"
               FROM downloads d JOIN download_files f ON f.id = d.file_id
               JOIN accounts a ON a.id = d.account_id AND a.disabled = 0
               JOIN profiles r ON r.id = d.profile_id AND r.account_id = a.id
               JOIN account_devices v ON v.account_id = a.id AND v.id = ?4
               JOIN copy_parts p ON p.copy_id = d.copy_id JOIN files s ON s.id = p.file_id
               WHERE d.id = ?1 AND d.account_id = ?2 AND d.profile_id = ?3 AND d.remove = 0
                 AND d.state IN ('queued','converting','ready','collecting')
                 AND ((?5 AND d.reader_device = v.id AND v.app IS NOT NULL)
                    OR (NOT ?5 AND d.device_id = v.id AND v.keeps AND v.app IS NULL))
                 AND d.copy_id = f.copy_id AND d.audio = f.audio AND d.size = f.size AND d.burned = f.burned"#,
            self.id,
            self.access.account,
            self.access.profile,
            self.access.device,
            transient,
            hashes
        )
        .fetch_optional(downloads.db().read())
        .await
        .map_err(DownloadError::from)?
        .ok_or(ReadError::Interrupted)?;
        let state = State::of(&row.state).ok_or(ReadError::Interrupted)?;
        if self.source.as_ref().is_some_and(|s| s != &row.current)
            || (state != State::Queued && row.source.as_ref() != Some(&row.current))
        {
            return Err(ReadError::Interrupted);
        }
        let catalog = downloads.inner.playback.catalog();
        let work = catalog.work_to_play(&access, row.work).await.map_err(DownloadError::from)?;
        if !work.is_some_and(|w| w.copies.iter().any(|c| c.id == row.copy && c.parts.len() == 1)) {
            return Err(DownloadError::NotFound.into());
        }
        let progress = (state == State::Converting && row.progress > 0.0).then_some(row.progress);
        let mut manifest = Manifest {
            state,
            progress,
            started: row.started,
            left_ms: left_ms(progress, row.started.zip(row.started_progress), downloads.now()),
            attempt: None,
            available: 0,
            hashes: Vec::new(),
            size: None,
        };
        match state {
            State::Ready => {
                let size =
                    row.bytes.and_then(|n| u64::try_from(n).ok()).filter(|n| *n > 0).ok_or(ReadError::Interrupted)?;
                manifest.size = Some(size);
                manifest.available = size;
                manifest.attempt = Some(row.attempt.unwrap_or(row.file));
                if let Some(chunks) = row.chunks {
                    manifest.hashes = parse_words(&chunks);
                }
            }
            State::Converting => {
                let growing = downloads.inner.growing.read().unwrap_or_else(PoisonError::into_inner);
                if let Some(prefix) = growing.get(&row.file) {
                    manifest.attempt = Some(prefix.attempt);
                    manifest.available = prefix.bytes;
                    if hashes {
                        manifest.hashes.clone_from(&prefix.hashes);
                    }
                }
            }
            State::Queued => {}
            _ => return Err(ReadError::Interrupted),
        }
        Ok((row.file, manifest))
    }
}

impl Reader {
    /// Follow this request while next() waits for bytes. An observer
    /// cannot keep the request alive or open a stream.
    pub fn observer(&self) -> Observer {
        self.binding.clone()
    }

    pub async fn manifest(&self) -> Result<Manifest, ReadError> {
        self.binding.manifest().await
    }

    /// Read at most one piece within the published prefix, pinned to an
    /// attempt. For verified collection use only the ranges covered by
    /// manifest hashes and verify each assembled chunk.
    pub async fn read_at(&self, attempt: Uuid, offset: u64, limit: usize) -> Result<Bytes, ReadError> {
        let (file, manifest) = self.binding.inspect(Inspect::Read).await?;
        if manifest.attempt != Some(attempt) || offset >= manifest.available || limit == 0 {
            return Err(ReadError::Interrupted);
        }
        self.read(file, attempt, offset, limit, &manifest).await
    }

    async fn finished(&self, file: Uuid, available: u64) -> Result<File, ReadError> {
        let downloads = &self.binding.downloads;
        let opened = File::open(downloads.file_path(file)).await;
        let missing = match &opened {
            Ok(input) => input.metadata().await?.len() < available,
            Err(err) => err.kind() == io::ErrorKind::NotFound,
        };
        if missing {
            // Don't keep a damaged cached file for the next retry.
            // Other readers still own their requests.
            if self.binding.source.is_some() {
                downloads.detach(Some(self.binding.id)).await.map_err(DownloadError::from)?;
                downloads.discard(file).await.map_err(DownloadError::from)?;
            }
            return Err(ReadError::Interrupted);
        }
        Ok(opened?)
    }

    async fn read(
        &self,
        file: Uuid,
        attempt: Uuid,
        offset: u64,
        limit: usize,
        manifest: &Manifest,
    ) -> Result<Bytes, ReadError> {
        let available = manifest.available;
        let mut input = if manifest.size.is_some() {
            self.finished(file, available).await?
        } else {
            match File::open(self.binding.downloads.part(attempt)).await {
                Ok(input) => input,
                Err(err) if err.kind() == io::ErrorKind::NotFound => self.finished(file, available).await?,
                Err(err) => return Err(err.into()),
            }
        };
        input.seek(io::SeekFrom::Start(offset)).await?;
        let mut bytes = vec![0; limit.min(PIECE).min(usize::try_from(available - offset).unwrap_or(usize::MAX))];
        input.read_exact(&mut bytes).await?;
        // The file could have been replaced or access lost during the open.
        if self.binding.inspect(Inspect::Read).await?.1.attempt != Some(attempt) {
            return Err(ReadError::Interrupted);
        }
        Ok(Bytes::from(bytes))
    }

    /// One response, from byte zero. Only a successful finalization gives
    /// EOF. Propagate errors as body errors, including after headers.
    pub async fn next(&mut self) -> Result<Option<Bytes>, ReadError> {
        if self.failed {
            return Err(ReadError::Interrupted);
        }
        let result = self.advance().await;
        if result.is_err() {
            self.failed = true;
            self.lease.take();
        }
        result
    }

    async fn advance(&mut self) -> Result<Option<Bytes>, ReadError> {
        loop {
            let (file, manifest) = self.binding.inspect(Inspect::Read).await?;
            if let Some(attempt) = manifest.attempt {
                if self.offset < manifest.available {
                    let bytes = self.read(file, attempt, self.offset, PIECE, &manifest).await?;
                    self.binding.pinned.get_or_init(|| attempt);
                    self.offset += bytes.len() as u64;
                    return Ok(Some(bytes));
                }
                if manifest.size == Some(self.offset) {
                    return Ok(None);
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}
