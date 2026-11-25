//! Speaking to the transcoder (playback.md#the-transcoder): over HTTP, with
//! the types in `transcoder-api`, and its token on every request
//! (TRANSCODER.md#authentication).

use std::fmt;
use std::sync::{Arc, Once};
use std::time::Duration;

use bytes::Bytes;
use reqwest::{StatusCode, Url};
use tokio::sync::watch;
use transcoder_api::{API_VERSION, ErrorBody, MediaInfo, ProbeRequest, TranscoderInfo};

/// How long the transcoder may take to take a connection.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a probe may take: its own limits are shorter (a share whose
/// disks sleep), so this only catches a transcoder that stopped answering.
const PROBE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long the transcoder's information may take.
const INFO_TIMEOUT: Duration = Duration::from_secs(30);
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
    /// It speaks another version of the protocol.
    #[error("the transcoder speaks version {theirs} of its protocol, and this server version {API_VERSION}")]
    Version { theirs: u32 },
}

impl TranscoderError {
    /// The code of an error the transcoder answered with.
    pub fn code(&self) -> Option<&str> {
        match self {
            Self::Refused { code, .. } => Some(code),
            _ => None,
        }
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
    /// the protocol is refused.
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
        let info: TranscoderInfo = transcoder.get_json("v1/info", INFO_TIMEOUT).await?;
        if info.api_version != API_VERSION {
            return Err(TranscoderError::Version { theirs: info.api_version });
        }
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

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        timeout: Duration,
    ) -> Result<T, TranscoderError> {
        let url = self.url(path)?;
        let response = self.client.get(url).bearer_auth(&*self.token).timeout(timeout).send().await;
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

/// The body of a successful answer, read up to [`ANSWER_AT_MOST`]; an
/// error for any other.
async fn answer(response: Result<reqwest::Response, reqwest::Error>) -> Result<Bytes, TranscoderError> {
    // Without the address: it may carry nothing secret, but errors here
    // are logged, and it says nothing a person can act on.
    let mut response = response.map_err(|err| TranscoderError::Unreachable(err.without_url().to_string()))?;
    let status = response.status();
    let mut body = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if body.len().saturating_add(chunk.len()) > ANSWER_AT_MOST {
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

    pub(crate) fn set(&self, transcoder: Option<Transcoder>) {
        self.current.send_replace(transcoder);
    }
}
