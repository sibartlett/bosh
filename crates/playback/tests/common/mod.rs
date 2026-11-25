//! A fake transcoder: it answers `GET /v1/info` and `POST /v1/probe` as the
//! real one does, to its token alone, and remembers what it was asked to
//! probe.

#![allow(clippy::unwrap_used, dead_code)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use transcoder_api::{
    API_VERSION, Capabilities, ErrorBody, MediaInfo, MediaStream, ProbeRequest, StreamKind, TranscoderInfo,
};

/// Where the fake looks for the token it takes: given, or read from a file
/// each time (the managed transcoder's, made at its start).
#[derive(Clone)]
pub enum Token {
    Is(String),
    InFile(PathBuf),
}

#[derive(Clone)]
pub struct Fake {
    pub token: Token,
    pub probe_version: u32,
    pub ffprobe: bool,
    pub asked: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    pub fn new(token: &str) -> Self {
        Self { token: Token::Is(token.into()), probe_version: 1, ffprobe: true, asked: Arc::default() }
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// Serves it on a loopback port.
    pub async fn serve(self) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new().route("/v1/info", get(info)).route("/v1/probe", post(probe)).with_state(self);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        addr
    }

    fn allows(&self, headers: &HeaderMap) -> bool {
        let token = match &self.token {
            Token::Is(token) => token.clone(),
            Token::InFile(path) => std::fs::read_to_string(path).unwrap_or_default(),
        };
        let presented = headers.get("authorization").and_then(|v| v.to_str().ok());
        !token.is_empty() && presented == Some(&format!("Bearer {token}"))
    }
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, Json(ErrorBody { code: code.into(), message: format!("{code}!") })).into_response()
}

async fn info(State(fake): State<Fake>, headers: HeaderMap) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    Json(TranscoderInfo {
        name: "bosh-transcoder".into(),
        version: "0.0.0".into(),
        api_version: API_VERSION,
        capabilities: Capabilities {
            ffprobe_available: fake.ffprobe,
            probe_version: fake.probe_version,
            ..Capabilities::default()
        },
        ..TranscoderInfo::default()
    })
    .into_response()
}

/// A file named `broken` FFprobe rejects; one named `asleep` times out;
/// any other is an hour of HEVC with English audio.
async fn probe(State(fake): State<Fake>, headers: HeaderMap, Json(request): Json<ProbeRequest>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    fake.asked.lock().unwrap().push(request.path.clone());
    if request.path.contains("broken") {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "ffmpeg_failed");
    }
    if request.path.contains("asleep") {
        return error(StatusCode::GATEWAY_TIMEOUT, "timeout");
    }
    Json(MediaInfo {
        container: Some("mkv".into()),
        duration_ms: Some(3_600_000),
        bitrate: Some(8_000_000),
        streams: vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec: "hevc".into(),
                width: Some(1920),
                height: Some(1080),
                ..MediaStream::default()
            },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: "aac".into(),
                language: Some("eng".into()),
                channels: Some(2),
                ..MediaStream::default()
            },
        ],
        ..MediaInfo::default()
    })
    .into_response()
}
