//! A fake transcoder, trimmed from the casting tests' (crates/cast/src/tests/transcoder.rs):
//! it answers `GET /v1/info`, HLS jobs (`POST /v1/jobs`, their files,
//! `DELETE`, touches), `POST /v1/hold` and text subtitles
//! (`POST /v1/subtitles`) as the real one does, to its token alone, and
//! remembers what it was asked.

#![allow(clippy::unwrap_used, dead_code)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use transcoder_api::{
    API_VERSION, Capabilities, ErrorBody, JobCreated, JobRequest, Limits, SUBTITLES_AFTER_HEADER,
    SUBTITLES_COMPLETE_HEADER, SubtitleRequest, TranscoderInfo, VideoPlan,
};

pub const TOKEN: &str = "fake-transcoder-token";

#[derive(Clone, Default)]
pub struct Fake {
    /// Jobs made, and those still running.
    pub jobs: Arc<Mutex<Vec<(String, JobRequest)>>>,
    pub running: Arc<Mutex<Vec<String>>>,
    /// Subtitle tracks and files asked for.
    pub subtitles: Arc<Mutex<Vec<SubtitleRequest>>>,
}

impl Fake {
    /// Serves it on a loopback port.
    pub async fn serve(self) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new()
            .route("/v1/info", get(info))
            .route("/v1/jobs", post(create_job))
            .route("/v1/jobs/{id}", axum::routing::delete(delete_job))
            .route("/v1/jobs/{id}/touch", post(touch_job))
            .route("/v1/jobs/{id}/{file}", get(job_file))
            .route("/v1/hold", post(hold))
            .route("/v1/subtitles", post(subtitles))
            .with_state(self);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        addr
    }
}

fn allows(headers: &HeaderMap) -> bool {
    headers.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"))
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, Json(ErrorBody { code: code.into(), message: format!("{code}!") })).into_response()
}

async fn info(headers: HeaderMap) -> Response {
    if !allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    Json(TranscoderInfo {
        name: "bosh-transcoder".into(),
        version: "0.0.0".into(),
        api_version: API_VERSION,
        capabilities: Capabilities {
            ffprobe_available: true,
            probe_version: 1,
            fmp4_segments: true,
            subtitle_burn_image: true,
            subtitle_burn_text: true,
            audio_sample_rate: true,
            ..Capabilities::default()
        },
        limits: Limits { max_jobs: 8, max_hw_jobs: 0 },
        ..TranscoderInfo::default()
    })
    .into_response()
}

async fn create_job(State(fake): State<Fake>, headers: HeaderMap, Json(request): Json<JobRequest>) -> Response {
    if !allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let mut jobs = fake.jobs.lock().unwrap();
    let id = format!("job{}", jobs.len() + 1);
    jobs.push((id.clone(), request.clone()));
    fake.running.lock().unwrap().push(id.clone());
    let created = JobCreated {
        id,
        duration_ms: request.media.as_ref().and_then(|m| m.duration_ms).unwrap_or(3_600_000),
        segment_seconds: request.segment_seconds.unwrap_or(4.0),
        segment_count: 600,
        segment_format: request.segment_format,
        video: request.video.as_ref().map(|v| VideoPlan { mode: v.mode, ..VideoPlan::default() }),
        variants: u32::try_from(request.variants.len()).unwrap(),
        ..JobCreated::default()
    };
    (StatusCode::CREATED, Json(created)).into_response()
}

async fn delete_job(State(fake): State<Fake>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    fake.running.lock().unwrap().retain(|j| *j != id);
    StatusCode::NO_CONTENT.into_response()
}

async fn touch_job(State(fake): State<Fake>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if !fake.running.lock().unwrap().contains(&id) {
        return error(StatusCode::NOT_FOUND, "job_not_found");
    }
    StatusCode::NO_CONTENT.into_response()
}

/// A playlist names its one segment; a segment is its name's bytes.
async fn job_file(State(fake): State<Fake>, headers: HeaderMap, Path((id, file)): Path<(String, String)>) -> Response {
    if !allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if !fake.running.lock().unwrap().contains(&id) {
        return error(StatusCode::NOT_FOUND, "job_not_found");
    }
    match file.as_str() {
        "master.m3u8" => (
            [("content-type", "application/vnd.apple.mpegurl")],
            "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000000\nindex.m3u8\n",
        )
            .into_response(),
        "index.m3u8" => (
            [("content-type", "application/vnd.apple.mpegurl")],
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n\
             #EXTINF:6.000,\n0.ts\n#EXT-X-ENDLIST\n",
        )
            .into_response(),
        name if name.ends_with(".ts") || name.ends_with(".m4s") => {
            ([("content-type", "video/mp2t")], format!("segment {name}")).into_response()
        }
        _ => error(StatusCode::NOT_FOUND, "not_found"),
    }
}

async fn hold(headers: HeaderMap) -> Response {
    if !allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    StatusCode::NO_CONTENT.into_response()
}

/// A file's track 2 (the first time asked, partly read: its first cue
/// only; then past what was read, as asked), or a subtitle file beside it
/// (`.srt`), whole.
async fn subtitles(State(fake): State<Fake>, headers: HeaderMap, Json(request): Json<SubtitleRequest>) -> Response {
    if !allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let asked_before = {
        let mut asked = fake.subtitles.lock().unwrap();
        let before = asked.iter().any(|r| r.path == request.path && r.stream_index == request.stream_index);
        asked.push(request.clone());
        before
    };
    // Whole cues, as the transcoder reads them out.
    let vtt = "WEBVTT\n\n00:00.000 --> 00:01.000\nHello\n\n";
    if request.stream_index.is_none() && request.path.ends_with(".srt") {
        return ([("content-type", "text/vtt"), (SUBTITLES_COMPLETE_HEADER, "1")], format!("{vtt}\nBonjour\n"))
            .into_response();
    }
    if request.stream_index != Some(2) {
        return error(StatusCode::BAD_REQUEST, "bad_request");
    }
    if request.partial && !asked_before {
        return ([("content-type", "text/vtt"), (SUBTITLES_COMPLETE_HEADER, "0")], vtt.to_owned()).into_response();
    }
    let whole = format!("{vtt}00:02.000 --> 00:03.000\nGoodbye\n");
    if request.partial {
        // Past what was read before, as asked.
        let after = usize::try_from(request.after).unwrap_or(usize::MAX).min(whole.len());
        let said = request.after.to_string();
        let headers = [("content-type", "text/vtt"), (SUBTITLES_COMPLETE_HEADER, "1"), (SUBTITLES_AFTER_HEADER, &said)];
        return (headers, whole[after..].to_owned()).into_response();
    }
    ([("content-type", "text/vtt"), (SUBTITLES_COMPLETE_HEADER, "1")], whole).into_response()
}
