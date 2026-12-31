//! Speaking to the transcoder (playback.md#the-transcoder): over HTTP, with
//! the types in `transcoder-api`, and its token on every request
//! (TRANSCODER.md#authentication).

use std::fmt;
use std::sync::{Arc, Once};
use std::time::Duration;

use bytes::Bytes;
use integrations::Connections;
use reqwest::{StatusCode, Url};
use sources_api::{Locator, Reader, SourceError, SourcePath};
use tokio::sync::watch;
use transcoder_api::{
    ANSWER_WAIT, API_VERSION, ConversionStatus, ErrorBody, HoldRequest, JobCreated, JobRequest, KeyframesRequest,
    LiveCreated, LiveRequest, LiveStatus, MediaInfo, PrefetchRequest, Prefetched, ProbeRequest,
    SUBTITLES_COMPLETE_HEADER, SubtitleRequest, TranscoderInfo, TrickplayInfo, TrickplayProgress, TrickplayRequest,
};
use uuid::Uuid;

/// How long the transcoder may take to take a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a probe may take: its own limits are shorter (a share whose
/// disks sleep, a file FFprobe fails on tried again), so this only catches a
/// transcoder that stopped answering.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// How long the transcoder's information may take.
const INFO_TIMEOUT: Duration = Duration::from_secs(30);
/// How long making a job may take: it reads the file's start, and its
/// keyframes for a remux, and says so itself when the file's drive doesn't
/// answer.
const JOB_TIMEOUT: Duration = ANSWER_WAIT;
/// How long a job's file may take to start coming: the transcoder waits
/// 45 seconds for a segment before it answers `timeout`.
const FILE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a text subtitle track may take to start coming: a `partial`
/// one answers within a few seconds, with what it has, or says that the
/// file's drive doesn't answer.
const SUBTITLES_TIMEOUT: Duration = ANSWER_WAIT;
/// How long a whole text subtitle track may take to read out of its file.
pub(crate) const WHOLE_SUBTITLES_TIMEOUT: Duration = Duration::from_secs(30 * 60);
/// A whole text subtitle track's WebVTT, at most.
const WHOLE_SUBTITLES_AT_MOST: usize = 16 * 1024 * 1024;
/// How long a set of seek previews may take to make: the transcoder's own
/// limit is an hour or more for a big file, not counting while it's paused
/// for playback, so this only catches one that stopped answering.
const TRICKPLAY_TIMEOUT: Duration = Duration::from_secs(12 * 60 * 60);
/// How long a sheet of seek previews may take to fetch.
const SHEET_TIMEOUT: Duration = Duration::from_secs(60);
/// A sheet's bytes, at most: about half a megabyte at 320 pixels wide.
const SHEET_AT_MOST: usize = 8 * 1024 * 1024;
/// How long a small request (ending a job, a hold) may take.
const SHORT_TIMEOUT: Duration = Duration::from_secs(10);
/// A read ahead: the transcoder spends ten seconds on one at most, waiting
/// its turn included.
const PREFETCH_TIMEOUT: Duration = Duration::from_secs(15);
/// A job's id, as the transcoder makes them, at most.
const JOB_ID_AT_MOST: usize = 128;
/// The most of an answer read: a probe is kept only up to
/// [`catalog::PROBE_AT_MOST`], and an error's message is short.
const ANSWER_AT_MOST: usize = 256 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum TranscoderError {
    /// It couldn't be reached, or stopped answering.
    #[error("the transcoder can't be reached: {0}")]
    Unreachable(String),
    /// It answered with an error of its own (TRANSCODER.md#errors).
    #[error("the transcoder answered {status} ({code}): {message}")]
    Refused { status: u16, code: String, message: String },
    /// Its answer was too long, or not what the protocol says.
    #[error("the transcoder's answer can't be read: {0}")]
    Unreadable(String),
    /// It gave what it could of a file that a read error cut short.
    #[error("the file couldn't be read to its end")]
    CutShort,
    /// It speaks another version of the protocol.
    #[error(
        "the transcoder is version {release} and speaks version {theirs} of its protocol, and this server is \
         version {RELEASE} and speaks version {API_VERSION}: use the transcoder of the same release"
    )]
    Version { theirs: u32, release: String },
    /// It is from another release: the server and the transcoder are built
    /// together, and neither keeps fallbacks for another's (ops.md#upgrades).
    #[error(
        "the transcoder is version {theirs} and this server version {RELEASE}: use the transcoder of the same release"
    )]
    Release { theirs: String },
}

/// This server's release, which the transcoder's must match exactly.
const RELEASE: &str = env!("CARGO_PKG_VERSION");
/// The longest release name kept from a transcoder's answer, for the
/// message refusing it.
const RELEASE_AT_MOST: usize = 64;

impl TranscoderError {
    /// The code of an error the transcoder answered with.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Refused { code, .. } => Some(code),
            _ => None,
        }
    }

    /// Whether the transcoder couldn't take the request: it wasn't there, or
    /// was full or stopping.
    pub fn is_away(&self) -> bool {
        matches!(self, Self::Unreachable(_)) || self.code() == Some("busy")
    }

    /// Whether the file couldn't be read, or not to its end: it may be later.
    pub fn is_unread(&self) -> bool {
        matches!(self, Self::CutShort) || self.code() == Some("unread")
    }
}

/// A transcoder at an address, with its token. Cheap to clone.
#[derive(Clone)]
pub struct Transcoder {
    base: Url,
    token: Arc<str>,
    client: reqwest::Client,
    info: Arc<TranscoderInfo>,
}

impl fmt::Debug for Transcoder {
    // Never the token.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transcoder").field("base", &self.base.as_str()).finish_non_exhaustive()
    }
}

/// What every request to the transcoder carries besides its token: the id
/// of the request it's part of, so the transcoder's lines name it too
/// (ops.md#logs).
fn carried() -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Some(id) = context::RequestId::current()
        && let Ok(value) = reqwest::header::HeaderValue::from_str(&id.to_string())
    {
        headers.insert("x-request-id", value);
    }
    headers
}

/// The TLS provider is installed once, as `integrations` does: reqwest's
/// client takes one even for plain HTTP.
fn install_tls_provider() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

impl Transcoder {
    /// Connects to the transcoder at `base` (`http://127.0.0.1:7540/`) with
    /// `token`, and reads what it is: one that speaks another version of
    /// the protocol, or is from another release, is refused.
    pub async fn connect(base: Url, token: &str) -> Result<Self, TranscoderError> {
        install_tls_provider();
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            // The transcoder never redirects, and a proxy has no business
            // seeing its token.
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .map_err(|err| TranscoderError::Unreachable(err.to_string()))?;
        let mut transcoder = Self { base, token: token.into(), client, info: Arc::new(TranscoderInfo::default()) };
        // Its version first: another version's answer may not read as this one's.
        let said: serde_json::Value = transcoder.get_json("v1/info", INFO_TIMEOUT).await?;
        let version = said.get("api_version").and_then(serde_json::Value::as_u64).and_then(|v| u32::try_from(v).ok());
        let release = said.get("version").and_then(serde_json::Value::as_str);
        let shown = || release.unwrap_or("unknown").chars().take(RELEASE_AT_MOST).collect::<String>();
        // Both: every development build is release 0.0.0.
        match version {
            Some(API_VERSION) => {}
            Some(theirs) => return Err(TranscoderError::Version { theirs, release: shown() }),
            None => return Err(TranscoderError::Unreadable("it doesn't say its protocol version".into())),
        }
        match release {
            Some(RELEASE) => {}
            Some(_) => return Err(TranscoderError::Release { theirs: shown() }),
            None => return Err(TranscoderError::Unreadable("it doesn't say its version".into())),
        }
        let info: TranscoderInfo =
            serde_json::from_value(said).map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        transcoder.info = Arc::new(info);
        Ok(transcoder)
    }

    /// What it said it is and can do when it was connected to.
    pub fn info(&self) -> &TranscoderInfo {
        &self.info
    }

    /// The version of the probes it makes.
    pub fn probe_version(&self) -> u32 {
        self.info.capabilities.probe_version
    }

    /// Whether it can probe at all: it found FFprobe.
    pub fn can_probe(&self) -> bool {
        self.info.capabilities.ffprobe_available
    }

    /// Probes the media at `input` (a path it can open, or an `http://`
    /// address): what it found, and its answer whole, as JSON.
    pub async fn probe(&self, input: &str) -> Result<(MediaInfo, Bytes), TranscoderError> {
        let request = ProbeRequest { path: input.to_owned(), urgent: false };
        let body = self.post("v1/probe", &request, PROBE_TIMEOUT).await?;
        let info = serde_json::from_slice(&body).map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        Ok((info, body))
    }

    /// The version of the seek previews it makes (0 for one that makes
    /// none it numbers).
    pub fn trickplay_version(&self) -> u32 {
        self.info.capabilities.trickplay_version
    }

    /// The seek-preview sets it makes at once, one at least.
    pub fn trickplay_runs(&self) -> u32 {
        self.info.capabilities.trickplay_runs.max(1)
    }

    /// Makes a set of seek previews of the video at `input`, `width` pixels
    /// wide (TRANSCODER.md#background-work): what it made, its sheets to
    /// fetch with [`Transcoder::trickplay_sheet`]. It takes as long as the
    /// file takes to read, waiting while playback starts or transcodes.
    pub async fn trickplay(&self, input: &str, width: u32) -> Result<TrickplayInfo, TranscoderError> {
        let request = TrickplayRequest { path: input.to_owned(), interval_ms: None, width: Some(width) };
        let body = self.post("v1/trickplay", &request, TRICKPLAY_TIMEOUT).await?;
        let info: TrickplayInfo =
            serde_json::from_slice(&body).map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        if !is_job_id(&info.id) {
            return Err(TranscoderError::Unreadable("the set's id isn't a name".into()));
        }
        Ok(info)
    }

    /// How far a set of seek previews being made of the video at `input`
    /// has got, 0 to 1: `None` when it isn't being made now (waiting its
    /// turn).
    pub async fn trickplay_progress(&self, input: &str) -> Result<Option<f64>, TranscoderError> {
        let sets: Vec<TrickplayProgress> = self.get_json("v1/trickplay/progress", SHORT_TIMEOUT).await?;
        Ok(sets.into_iter().find(|s| s.path == input).map(|s| s.progress.clamp(0.0, 1.0)).filter(|p| p.is_finite()))
    }

    /// Sheet `n` of a set of seek previews, as JPEG.
    pub async fn trickplay_sheet(&self, id: &str, n: u32) -> Result<Bytes, TranscoderError> {
        if !is_job_id(id) {
            return Err(TranscoderError::Unreadable("a set's id isn't a name".into()));
        }
        let url = self.url(&format!("v1/trickplay/{id}/{n}.jpg"))?;
        let response =
            self.client.get(url).bearer_auth(&*self.token).headers(carried()).timeout(SHEET_TIMEOUT).send().await;
        answer_at_most(response, SHEET_AT_MOST).await
    }

    /// Makes an HLS job (TRANSCODER.md#jobs): its segments are made as
    /// they're asked for.
    pub async fn create_job(&self, request: &JobRequest) -> Result<JobCreated, TranscoderError> {
        let body = self.post("v1/jobs", request, JOB_TIMEOUT).await?;
        let created: JobCreated =
            serde_json::from_slice(&body).map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        if !is_job_id(&created.id) {
            return Err(TranscoderError::Unreadable("the job's id isn't one".into()));
        }
        Ok(created)
    }

    /// Ends a job: its process stops and its segments go. One already gone
    /// is ended.
    pub async fn delete_job(&self, id: &str) -> Result<(), TranscoderError> {
        let url = self.job_url(id, None)?;
        let response =
            self.client.delete(url).bearer_auth(&*self.token).headers(carried()).timeout(SHORT_TIMEOUT).send().await;
        match answer(response).await {
            Ok(_) => Ok(()),
            Err(TranscoderError::Refused { status: 404, .. }) => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// A job's file (a playlist, a segment, an fMP4 init), as it comes:
    /// the caller reads its body. `file` is one of the names a job's
    /// playlists give, checked by the caller.
    pub async fn job_file(
        &self,
        id: &str,
        file: &str,
        reader: Uuid,
        sizes: Option<&str>,
    ) -> Result<reqwest::Response, TranscoderError> {
        let url = self.job_url(id, Some(file))?;
        let mut request = self.client.get(url);
        if let Some(sizes) = sizes {
            request = request.header(transcoder_api::RENDITIONS_HEADER, sizes);
        }
        let response = request
            .bearer_auth(&*self.token)
            .headers(carried())
            .header(transcoder_api::READER_HEADER, reader.simple().to_string())
            .timeout(FILE_TIMEOUT)
            .send()
            .await
            .map_err(|err| TranscoderError::Unreachable(err.without_url().to_string()))?;
        if response.status().is_success() {
            return Ok(response);
        }
        // An error's body is short: read as any other answer's.
        match answer(Ok(response)).await {
            Err(err) => Err(err),
            Ok(_) => Err(TranscoderError::Unreadable("a failure read as a success".into())),
        }
    }

    /// A text subtitle track as WebVTT (TRANSCODER.md#subtitles), as it
    /// comes: the caller reads its body, and its `X-Bosh-Complete` header
    /// for a `partial` one.
    pub async fn subtitles(&self, request: &SubtitleRequest) -> Result<reqwest::Response, TranscoderError> {
        self.subtitles_within(request, SUBTITLES_TIMEOUT).await
    }

    /// A whole text subtitle track as WebVTT, for a converted download:
    /// read out of the whole file, which takes as long as reading it. One that
    /// a read error cut short is an error.
    pub async fn whole_subtitles(&self, request: &SubtitleRequest) -> Result<Bytes, TranscoderError> {
        let response = self.subtitles_within(request, WHOLE_SUBTITLES_TIMEOUT).await?;
        if response.headers().get(SUBTITLES_COMPLETE_HEADER).is_some_and(|complete| complete == "0") {
            return Err(TranscoderError::CutShort);
        }
        answer_at_most(Ok(response), WHOLE_SUBTITLES_AT_MOST).await
    }

    async fn subtitles_within(
        &self,
        request: &SubtitleRequest,
        timeout: Duration,
    ) -> Result<reqwest::Response, TranscoderError> {
        let url = self.url("v1/subtitles")?;
        let body = serde_json::to_vec(request).map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        let response = self
            .client
            .post(url)
            .bearer_auth(&*self.token)
            .headers(carried())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .timeout(timeout)
            .send()
            .await
            .map_err(|err| TranscoderError::Unreachable(err.without_url().to_string()))?;
        if response.status().is_success() {
            return Ok(response);
        }
        match answer(Ok(response)).await {
            Err(err) => Err(err),
            Ok(_) => Err(TranscoderError::Unreadable("a failure read as a success".into())),
        }
    }

    /// Starts converting a whole file (TRANSCODER.md#conversions), or finds
    /// the conversion made for the same input and request already.
    pub async fn create_conversion(&self, request: &JobRequest) -> Result<ConversionStatus, TranscoderError> {
        let body = self.post("v1/conversions", request, JOB_TIMEOUT).await?;
        let status: ConversionStatus =
            serde_json::from_slice(&body).map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        if !is_job_id(&status.id) {
            return Err(TranscoderError::Unreadable("the conversion's id isn't one".into()));
        }
        Ok(status)
    }

    /// Where a conversion is; asking counts as wanting it still.
    pub async fn conversion(&self, id: &str) -> Result<ConversionStatus, TranscoderError> {
        if !is_job_id(id) {
            return Err(TranscoderError::Unreadable("a conversion's id isn't a name".into()));
        }
        self.get_json(&format!("v1/conversions/{id}"), SHORT_TIMEOUT).await
    }

    /// Ends a conversion: FFmpeg stops, and its file goes. One already gone
    /// is ended.
    pub async fn delete_conversion(&self, id: &str) -> Result<(), TranscoderError> {
        let url = self.conversion_url(id, false)?;
        let response =
            self.client.delete(url).bearer_auth(&*self.token).headers(carried()).timeout(SHORT_TIMEOUT).send().await;
        match answer(response).await {
            Ok(_) | Err(TranscoderError::Refused { status: 404, .. }) => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// A whole conversion's file, as it comes: the caller reads its body.
    /// No time limit past its start, as a big file takes as long as it
    /// takes over the network.
    pub async fn conversion_file(&self, id: &str) -> Result<reqwest::Response, TranscoderError> {
        self.converted(self.conversion_url(id, true)?).await
    }

    pub(crate) async fn conversion_prefix(
        &self,
        id: &str,
        attempt: &str,
        start: u64,
        end: u64,
    ) -> Result<reqwest::Response, TranscoderError> {
        if !is_job_id(id) || !is_job_id(attempt) || start >= end {
            return Err(TranscoderError::Unreadable("invalid conversion interval".into()));
        }
        self.converted(self.url(&format!("v1/conversions/{id}/prefix/{attempt}/{start}/{end}"))?).await
    }

    async fn converted(&self, url: Url) -> Result<reqwest::Response, TranscoderError> {
        let response = self
            .client
            .get(url)
            .bearer_auth(&*self.token)
            .headers(carried())
            .send()
            .await
            .map_err(|err| TranscoderError::Unreachable(err.without_url().to_string()))?;
        if response.status().is_success() {
            return Ok(response);
        }
        match answer(Ok(response)).await {
            Err(err) => Err(err),
            Ok(_) => Err(TranscoderError::Unreadable("a failure read as a success".into())),
        }
    }

    /// `v1/conversions/{id}`, or its `/file`, the id checked to be a name.
    fn conversion_url(&self, id: &str, file: bool) -> Result<Url, TranscoderError> {
        if !is_job_id(id) {
            return Err(TranscoderError::Unreadable("a conversion's id isn't a name".into()));
        }
        self.url(&format!("v1/conversions/{id}{}", if file { "/file" } else { "" }))
    }

    /// Keeps a job from expiring while its player is paused and asks for
    /// nothing.
    pub async fn touch_job(&self, id: &str) -> Result<(), TranscoderError> {
        self.touch_sizes(id, None).await
    }

    pub(crate) async fn touch_sizes(&self, id: &str, sizes: Option<&str>) -> Result<(), TranscoderError> {
        if !is_job_id(id) {
            return Err(TranscoderError::Unreadable("a job's id isn't a name".into()));
        }
        let url = self.url(&format!("v1/jobs/{id}/touch"))?;
        let mut request = self.client.post(url);
        if let Some(sizes) = sizes {
            request = request.header(transcoder_api::RENDITIONS_HEADER, sizes);
        }
        let response = request.bearer_auth(&*self.token).headers(carried()).timeout(SHORT_TIMEOUT).send().await;
        answer(response).await.map(drop)
    }

    /// Its log levels from now on (`PUT /v1/log`).
    pub async fn set_log_filter(&self, filter: &str) -> Result<(), TranscoderError> {
        let url = self.url("v1/log")?;
        let body = serde_json::to_vec(&transcoder_api::LogFilterRequest { filter: filter.to_owned() })
            .map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        let response = self
            .client
            .put(url)
            .bearer_auth(&*self.token)
            .headers(carried())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .timeout(SHORT_TIMEOUT)
            .send()
            .await;
        answer(response).await.map(drop)
    }

    /// What it's doing now: its processes, how many use the hardware, and
    /// its jobs, for Activity's numbers (ops.md#metrics).
    pub async fn status(&self) -> Result<transcoder_api::TranscoderStatus, TranscoderError> {
        self.get_json("v1/status", SHORT_TIMEOUT).await
    }

    /// Whether `other` is this transcoder, at the same address: the managed
    /// transcoder moves to a new one when it restarts.
    pub fn same_as(&self, other: &Transcoder) -> bool {
        self.base == other.base && self.token == other.token
    }

    /// Holds the transcoder's background work while a playback it doesn't
    /// run itself (a direct play) goes on, for `ms` (a minute at most).
    pub async fn hold(&self, ms: u64) -> Result<(), TranscoderError> {
        self.post("v1/hold", &HoldRequest { ms: ms.min(60_000) }, SHORT_TIMEOUT).await.map(drop)
    }

    /// Reads ahead what a playback of the file at `path` from `start_ms`
    /// reads first (`POST /v1/prefetch`): its head, its index and its
    /// start, so they come from a cache, and the disk is awake, when it
    /// plays.
    pub async fn prefetch(&self, path: &str, start_ms: i64) -> Result<Prefetched, TranscoderError> {
        let request = PrefetchRequest { path: path.to_owned(), start_ms: Some(start_ms) };
        let body = self.post("v1/prefetch", &request, PREFETCH_TIMEOUT).await?;
        serde_json::from_slice(&body).map_err(|err| TranscoderError::Unreadable(err.to_string()))
    }

    /// Has the transcoder build the keyframe index of the file at `path`
    /// in the background, where the file has none of its own
    /// (`POST /v1/keyframes`): a copy of its video is cut at them.
    pub async fn keyframes(&self, path: &str) -> Result<(), TranscoderError> {
        self.post("v1/keyframes", &KeyframesRequest { path: path.to_owned() }, SHORT_TIMEOUT).await.map(drop)
    }

    /// Makes a live channel (TRANSCODER.md's live channels): an MPEG-TS
    /// stream sent in as it comes ([`Transcoder::feed_live`]), made into
    /// live HLS that every player of it reads.
    pub async fn create_live(&self, request: &LiveRequest) -> Result<LiveCreated, TranscoderError> {
        let body = self.post("v1/live", request, JOB_TIMEOUT).await?;
        let created: LiveCreated =
            serde_json::from_slice(&body).map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        if !is_job_id(&created.id) {
            return Err(TranscoderError::Unreadable("the live channel's id isn't one".into()));
        }
        Ok(created)
    }

    /// Sends a live channel its MPEG-TS, for as long as `input` gives it:
    /// answered when it ends, or the transcoder stops the channel. The
    /// server reads the provider; the transcoder never sees its address.
    pub async fn feed_live<S>(&self, id: &str, input: S) -> Result<(), TranscoderError>
    where
        S: futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
    {
        let url = self.live_url(id, Some("input"))?;
        let response = self
            .client
            .put(url)
            .bearer_auth(&*self.token)
            .headers(carried())
            .header(reqwest::header::CONTENT_TYPE, "video/mp2t")
            .body(reqwest::Body::wrap_stream(input))
            .send()
            .await;
        answer(response).await.map(drop)
    }

    /// A live channel's state, and what it makes of its input.
    pub async fn live_status(&self, id: &str) -> Result<LiveStatus, TranscoderError> {
        let url = self.live_url(id, None)?;
        let response =
            self.client.get(url).bearer_auth(&*self.token).headers(carried()).timeout(SHORT_TIMEOUT).send().await;
        let body = answer(response).await?;
        serde_json::from_slice(&body).map_err(|err| TranscoderError::Unreadable(err.to_string()))
    }

    /// A live channel's playlist or segment, as it comes: `file` is
    /// `index.m3u8` or a segment it names, checked by the caller.
    pub async fn live_file(&self, id: &str, file: &str) -> Result<reqwest::Response, TranscoderError> {
        let url = self.live_url(id, Some(file))?;
        let response = self
            .client
            .get(url)
            .bearer_auth(&*self.token)
            .headers(carried())
            .timeout(FILE_TIMEOUT)
            .send()
            .await
            .map_err(|err| TranscoderError::Unreachable(err.without_url().to_string()))?;
        if response.status().is_success() {
            return Ok(response);
        }
        match answer(Ok(response)).await {
            Err(err) => Err(err),
            Ok(_) => Err(TranscoderError::Unreadable("a failure read as a success".into())),
        }
    }

    /// Ends a live channel; one already gone is ended.
    pub async fn delete_live(&self, id: &str) -> Result<(), TranscoderError> {
        let url = self.live_url(id, None)?;
        let response =
            self.client.delete(url).bearer_auth(&*self.token).headers(carried()).timeout(SHORT_TIMEOUT).send().await;
        match answer(response).await {
            Ok(_) | Err(TranscoderError::Refused { status: 404, .. }) => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// `v1/live/{id}` or `v1/live/{id}/{file}`, both checked to be names.
    fn live_url(&self, id: &str, file: Option<&str>) -> Result<Url, TranscoderError> {
        if !is_job_id(id) || file.is_some_and(|f| !is_job_id(f)) {
            return Err(TranscoderError::Unreadable("a live channel's id or file isn't a name".into()));
        }
        match file {
            Some(file) => self.url(&format!("v1/live/{id}/{file}")),
            None => self.url(&format!("v1/live/{id}")),
        }
    }

    /// `v1/jobs/{id}` or `v1/jobs/{id}/{file}`, the id and the file checked
    /// to be names, so neither leaves the job's path.
    fn job_url(&self, id: &str, file: Option<&str>) -> Result<Url, TranscoderError> {
        if !is_job_id(id) || file.is_some_and(|f| !is_job_id(f)) {
            return Err(TranscoderError::Unreadable("a job's id or file isn't a name".into()));
        }
        match file {
            Some(file) => self.url(&format!("v1/jobs/{id}/{file}")),
            None => self.url(&format!("v1/jobs/{id}")),
        }
    }

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        timeout: Duration,
    ) -> Result<T, TranscoderError> {
        let url = self.url(path)?;
        let response = self.client.get(url).bearer_auth(&*self.token).headers(carried()).timeout(timeout).send().await;
        let body = answer(response).await?;
        serde_json::from_slice(&body).map_err(|err| TranscoderError::Unreadable(err.to_string()))
    }

    async fn post<T: serde::Serialize>(
        &self,
        path: &str,
        request: &T,
        timeout: Duration,
    ) -> Result<Bytes, TranscoderError> {
        let url = self.url(path)?;
        let body = serde_json::to_vec(request).map_err(|err| TranscoderError::Unreadable(err.to_string()))?;
        let response = self
            .client
            .post(url)
            .bearer_auth(&*self.token)
            .headers(carried())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body)
            .timeout(timeout)
            .send()
            .await;
        answer(response).await
    }

    fn url(&self, path: &str) -> Result<Url, TranscoderError> {
        self.base.join(path).map_err(|err| TranscoderError::Unreachable(err.to_string()))
    }
}

/// Letters, digits, `-`, `_` and `.` but not leading: a name that can't
/// leave the path it's joined to.
fn is_job_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= JOB_ID_AT_MOST
        && !id.starts_with('.')
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The body of a successful answer, read up to [`ANSWER_AT_MOST`]; an
/// error for any other.
async fn answer(response: Result<reqwest::Response, reqwest::Error>) -> Result<Bytes, TranscoderError> {
    answer_at_most(response, ANSWER_AT_MOST).await
}

/// The body of a successful answer, read up to `most` bytes; an error for
/// any other.
async fn answer_at_most(
    response: Result<reqwest::Response, reqwest::Error>,
    most: usize,
) -> Result<Bytes, TranscoderError> {
    // Without the address: it may carry nothing secret, but errors here
    // are logged, and it says nothing a person can act on.
    let mut response = response.map_err(|err| TranscoderError::Unreachable(err.without_url().to_string()))?;
    let status = response.status();
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if body.len().saturating_add(chunk.len()) > most {
                    return Err(TranscoderError::Unreadable("it's too long".into()));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(err) => return Err(TranscoderError::Unreachable(err.without_url().to_string())),
        }
    }
    if status.is_success() {
        return Ok(body.into());
    }
    let error: ErrorBody = serde_json::from_slice(&body).unwrap_or_else(|_| ErrorBody {
        code: if status == StatusCode::UNAUTHORIZED { "unauthorized" } else { "unknown" }.into(),
        message: String::from_utf8_lossy(body.get(..body.len().min(200)).unwrap_or_default()).into_owned(),
    });
    Err(TranscoderError::Refused { status: status.as_u16(), code: error.code, message: error.message })
}

/// The transcoder the server speaks to now, if any: the managed one once
/// it's up, none while it's starting or restarting. Cheap to clone.
#[derive(Clone)]
pub struct Transcoders {
    current: watch::Sender<Option<Transcoder>>,
}

impl Default for Transcoders {
    fn default() -> Self {
        Self::new()
    }
}

impl Transcoders {
    /// None yet.
    pub fn new() -> Self {
        Self { current: watch::Sender::new(None) }
    }

    /// One transcoder from the start: for tests, and a transcoder on its
    /// own.
    pub fn fixed(transcoder: Transcoder) -> Self {
        Self { current: watch::Sender::new(Some(transcoder)) }
    }

    pub fn current(&self) -> Option<Transcoder> {
        self.current.borrow().clone()
    }

    /// Changes as the transcoder comes and goes.
    pub fn changes(&self) -> watch::Receiver<Option<Transcoder>> {
        self.current.subscribe()
    }

    /// The transcoder running now: the managed transcoder's supervisor
    /// sets it as it starts and stops, and tests do.
    pub fn set(&self, transcoder: Option<Transcoder>) {
        self.current.send_replace(transcoder);
    }
}

/// Why a source's file can't be located for the transcoder.
#[derive(Debug)]
pub(crate) enum Unlocated {
    /// Its connection isn't open now.
    Closed,
    /// Its connection isn't a source, or its root or path can't be used.
    Unusable,
    /// The source's own answer: the file gone (`NotFound`), the source
    /// offline, or another error.
    Source(SourceError),
}

/// Where the transcoder reads the file at `path` under `root` of
/// connection `connection`: its path where its source has one, or an
/// address.
pub(crate) async fn locate(
    connections: &Connections,
    connection: Uuid,
    root: &str,
    path: &str,
) -> Result<Locator, Unlocated> {
    let open = connections.get(connection).ok_or(Unlocated::Closed)?;
    let backend = sources_api::source_of(open.as_ref()).ok_or(Unlocated::Unusable)?;
    let (Ok(source), Ok(path)) = (backend.at(root), SourcePath::new(path)) else { return Err(Unlocated::Unusable) };
    source.locate(&path, Reader::Transcoder).await.map_err(Unlocated::Source)
}
