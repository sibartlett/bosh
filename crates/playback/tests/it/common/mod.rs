//! A fake transcoder: it answers `GET /v1/info`, `POST /v1/probe`, HLS jobs
//! (`POST /v1/jobs`, their files, `DELETE`), `POST /v1/hold`, text
//! subtitles (`POST /v1/subtitles`) and seek previews (`POST /v1/trickplay`
//! and their sheets) as the real one does, to its token alone, and
//! remembers what it was asked.

#![allow(clippy::unwrap_used, dead_code)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use transcoder_api::{
    API_VERSION, Capabilities, DynamicRange, EncoderInfo, ErrorBody, HwAccel, JobCreated, JobRequest, KeyframesRequest,
    Limits, MediaInfo, MediaStream, PrefetchRequest, Prefetched, ProbeRequest, SUBTITLES_AFTER_HEADER,
    SUBTITLES_COMPLETE_HEADER, StreamKind, SubtitleRequest, TranscoderInfo, TrickplayInfo, TrickplayProgress,
    TrickplayRequest, VideoCodec, VideoMode, VideoPlan,
};

/// Where the fake looks for the token it takes: given, or read from a file
/// each time (the managed transcoder's, made at its start).
#[derive(Clone)]
pub enum Token {
    Is(String),
    InFile(PathBuf),
}

/// A file's sound, by the end of its path: (end, codec, channels, sample
/// rate).
pub type Audio = (String, String, i64, Option<i64>);

/// A file's video, by the end of its path: (end, codec, width, height); a
/// codec `hevc-hdr10` is HEVC Main 10 in HDR10.
pub type Video = (String, String, i64, i64);

#[derive(Clone)]
pub struct Fake {
    pub token: Token,
    pub probe_version: u32,
    pub ffprobe: bool,
    pub asked: Arc<Mutex<Vec<String>>>,
    /// Jobs made, by id, and those still running.
    pub jobs: Arc<Mutex<Vec<(String, JobRequest)>>>,
    pub running: Arc<Mutex<Vec<String>>>,
    pub holds: Arc<Mutex<u32>>,
    pub touches: Arc<Mutex<u32>>,
    /// The jobs touched, in order.
    pub touched: Arc<Mutex<Vec<String>>>,
    /// Files, by the end of their path, whose video is another codec and
    /// size: (end, codec, width, height).
    pub videos: Arc<Mutex<Vec<Video>>>,
    /// Files, by the end of their path, whose sound is another: its codec
    /// (`none`, no sound), channels and sample rate.
    pub audios: Arc<Mutex<Vec<Audio>>>,
    /// Files, by a part of their path, that can't be read now.
    pub unread: Arc<Mutex<Vec<String>>>,
    /// A copy of video asked for is converted: its keyframes aren't read
    /// yet, say.
    pub copies_converted: Arc<Mutex<bool>>,
    /// Jobs are made in another number of segments.
    pub segment_count: Arc<Mutex<u32>>,
    /// How long jobs say the film is, where its picture and sound end
    /// before the file says it does.
    pub film_ends: Arc<Mutex<Option<i64>>>,
    /// Files, by the end of their path, whose picture and sound end apart:
    /// when each does.
    pub ends: Arc<Mutex<Vec<(String, i64, i64)>>>,
    /// It encodes HEVC in hardware, Main 10 too, keeping HDR.
    pub hdr_hardware: bool,
    /// Files, by the end of their path, whose subtitles it can't read now.
    pub unreadable_subtitles: Arc<Mutex<Vec<String>>>,
    /// The most jobs it runs at once.
    pub max_jobs: u32,
    pub hold_create: Option<Arc<tokio::sync::Semaphore>>,
    pub release_requests: Arc<Mutex<Vec<String>>>,
    pub hold_release: Option<Arc<tokio::sync::Barrier>>,
    pub readers: Arc<Mutex<Vec<String>>>,
    pub second_audio: bool,
    /// Subtitle tracks asked for.
    pub subtitles: Arc<Mutex<Vec<SubtitleRequest>>>,
    /// Text tracks read out so far, by the end of their file's path: the
    /// WebVTT and whether it's whole.
    pub tracks: Arc<Mutex<Vec<(String, String, bool)>>>,
    /// It sends a track's whole text whatever `after` says, as it does a
    /// subtitle file's.
    pub ignores_after: bool,
    /// The version of seek previews it makes: 0, none.
    pub trickplay_version: u32,
    /// Seek previews asked for, by path.
    pub trickplays: Arc<Mutex<Vec<TrickplayRequest>>>,
    /// Sets of files named `held` wait until this is true, saying they're
    /// 38 % through meanwhile.
    pub released: Arc<tokio::sync::watch::Sender<bool>>,
    /// How far each set being made has got, as `GET /v1/trickplay/progress`
    /// says.
    pub reading: Arc<Mutex<Vec<TrickplayProgress>>>,
    /// Files read ahead, in order: their path and where from.
    pub prefetched: Arc<Mutex<Vec<Prefetch>>>,
    /// Files whose keyframes were asked to be indexed.
    pub indexed: Arc<Mutex<Vec<String>>>,
    /// Reads ahead are put off, as while a playback starts.
    pub puts_off_reads: Arc<Mutex<bool>>,
}

/// A file read ahead: its path, and where from.
pub type Prefetch = (String, Option<i64>);

/// A sheet of seek previews as the fake makes it: `n`'s bytes.
pub fn sheet(n: u32) -> Vec<u8> {
    format!("sheet {n} of a JPEG").into_bytes()
}

impl Fake {
    pub fn new(token: &str) -> Self {
        Self {
            token: Token::Is(token.into()),
            probe_version: 1,
            ffprobe: true,
            asked: Arc::default(),
            jobs: Arc::default(),
            running: Arc::default(),
            holds: Arc::default(),
            touches: Arc::default(),
            touched: Arc::default(),
            videos: Arc::default(),
            unread: Arc::default(),
            audios: Arc::default(),
            copies_converted: Arc::default(),
            segment_count: Arc::new(Mutex::new(600)),
            film_ends: Arc::default(),
            ends: Arc::default(),
            unreadable_subtitles: Arc::default(),
            hdr_hardware: false,
            max_jobs: 8,
            hold_create: None,
            hold_release: None,
            release_requests: Arc::default(),
            readers: Arc::default(),
            second_audio: false,
            subtitles: Arc::default(),
            tracks: Arc::default(),
            ignores_after: false,
            trickplay_version: 1,
            trickplays: Arc::default(),
            released: Arc::new(tokio::sync::watch::channel(false).0),
            reading: Arc::default(),
            prefetched: Arc::default(),
            indexed: Arc::default(),
            puts_off_reads: Arc::default(),
        }
    }

    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    /// Serves it on a loopback port.
    pub async fn serve(self) -> SocketAddr {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new()
            .route("/v1/info", get(info))
            .route("/v1/probe", post(probe))
            .route("/v1/jobs", post(create_job))
            .route("/v1/jobs/{id}", axum::routing::delete(delete_job))
            .route("/v1/jobs/{id}/touch", post(touch_job))
            .route("/v1/jobs/{id}/{file}", get(job_file))
            .route("/v1/hold", post(hold))
            .route("/v1/prefetch", post(prefetch))
            .route("/v1/keyframes", post(keyframes))
            .route("/v1/subtitles", post(subtitles))
            .route("/v1/trickplay", post(trickplay))
            .route("/v1/trickplay/progress", get(trickplay_progress))
            .route("/v1/trickplay/{id}/{file}", get(trickplay_sheet))
            .with_state(self);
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
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: API_VERSION,
        capabilities: Capabilities {
            ffprobe_available: fake.ffprobe,
            probe_version: fake.probe_version,
            subtitle_burn_image: true,
            subtitle_burn_text: true,
            hdr_transcode: fake.hdr_hardware,
            trickplay_version: fake.trickplay_version,
            encoders: if fake.hdr_hardware {
                vec![EncoderInfo {
                    name: "hevc_nvenc".into(),
                    codec: VideoCodec::Hevc,
                    hardware: true,
                    accel: HwAccel::Nvenc,
                    main10: true,
                    low_power: false,
                    max_sizes: Vec::new(),
                    reorder_frames: None,
                }]
            } else {
                Vec::new()
            },
            ..Capabilities::default()
        },
        limits: Limits { max_jobs: fake.max_jobs, max_hw_jobs: 0 },
        ..TranscoderInfo::default()
    })
    .into_response()
}

/// A file named `broken` FFprobe rejects; one named `asleep` times out; one
/// named in `unread` can't be read now;
/// any other is an hour of HEVC with English audio, English subtitles in
/// SubRip and French ones in PGS, unless its video is another in `videos`.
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
    if fake.unread.lock().unwrap().iter().any(|name| request.path.contains(name.as_str())) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "internal");
    }
    let (codec, width, height) = fake
        .videos
        .lock()
        .unwrap()
        .iter()
        .find(|(end, ..)| request.path.ends_with(end.as_str()))
        .map_or(("hevc".to_owned(), 1920, 1080), |(_, codec, w, h)| (codec.clone(), *w, *h));
    let (audio, channels, sample_rate) = fake
        .audios
        .lock()
        .unwrap()
        .iter()
        .find(|(end, ..)| request.path.ends_with(end.as_str()))
        .map_or(("aac".to_owned(), 2, None), |(_, codec, channels, rate)| (codec.clone(), *channels, *rate));
    let hdr = codec == "hevc-hdr10";
    let codec = if hdr { "hevc".to_owned() } else { codec };
    let mut info = MediaInfo {
        container: Some("mkv".into()),
        duration_ms: Some(3_600_000),
        bitrate: Some(8_000_000),
        streams: vec![
            MediaStream {
                index: 0,
                kind: StreamKind::Video,
                codec,
                width: Some(width),
                height: Some(height),
                profile: hdr.then(|| "Main 10".into()),
                bit_depth: hdr.then_some(10),
                dynamic_range: hdr.then_some(DynamicRange::Hdr10),
                ..MediaStream::default()
            },
            MediaStream {
                index: 1,
                kind: StreamKind::Audio,
                codec: audio.clone(),
                language: Some("eng".into()),
                channels: Some(channels),
                sample_rate,
                ..MediaStream::default()
            },
            MediaStream {
                index: 2,
                kind: StreamKind::Subtitle,
                codec: "subrip".into(),
                language: Some("eng".into()),
                title: Some("English".into()),
                text_based: Some(true),
                ..MediaStream::default()
            },
            MediaStream {
                index: 3,
                kind: StreamKind::Subtitle,
                codec: "hdmv_pgs_subtitle".into(),
                language: Some("fre".into()),
                text_based: Some(false),
                ..MediaStream::default()
            },
        ],
        ..MediaInfo::default()
    };
    if let Some((_, picture, sound)) = fake.ends.lock().unwrap().iter().find(|(end, ..)| request.path.ends_with(end)) {
        (info.streams[0].ends_ms, info.streams[1].ends_ms) = (Some(*picture), Some(*sound));
    }
    if fake.second_audio {
        info.streams.push(MediaStream { index: 4, language: Some("fre".into()), ..info.streams[1].clone() });
    }
    if audio == "none" {
        info.streams.retain(|s| s.kind != StreamKind::Audio);
    }
    Json(info).into_response()
}

/// A job for any input but one named `broken`.
async fn create_job(State(fake): State<Fake>, headers: HeaderMap, Json(request): Json<JobRequest>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if request.input.contains("broken") || request.input.contains("unencodable") {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "ffmpeg_failed");
    }
    if let Some(gate) = &fake.hold_create {
        gate.acquire().await.unwrap().forget();
    }
    let mut jobs = fake.jobs.lock().unwrap();
    let id = format!("job{}", jobs.len() + 1);
    jobs.push((id.clone(), request.clone()));
    fake.running.lock().unwrap().push(id.clone());
    let created = JobCreated {
        id,
        duration_ms: fake
            .film_ends
            .lock()
            .unwrap()
            .or(request.media.as_ref().and_then(|m| m.duration_ms))
            .unwrap_or(3_600_000),
        segment_seconds: request.segment_seconds.unwrap_or(4.0),
        segment_count: *fake.segment_count.lock().unwrap(),
        segment_format: request.segment_format,
        video: request.video.as_ref().map(|v| VideoPlan {
            mode: if *fake.copies_converted.lock().unwrap() { VideoMode::Transcode } else { v.mode },
            ..VideoPlan::default()
        }),
        variants: u32::try_from(request.variants.len()).unwrap(),
        ..JobCreated::default()
    };
    (StatusCode::CREATED, Json(created)).into_response()
}

async fn delete_job(State(fake): State<Fake>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if let Some(id) = headers.get("x-request-id") {
        fake.release_requests.lock().unwrap().push(id.to_str().unwrap().to_owned());
    }
    if let Some(gate) = &fake.hold_release {
        gate.wait().await;
        gate.wait().await;
    }
    let mut running = fake.running.lock().unwrap();
    match running.iter().position(|j| *j == id) {
        Some(i) => {
            running.remove(i);
            StatusCode::NO_CONTENT.into_response()
        }
        None => error(StatusCode::NOT_FOUND, "job_not_found"),
    }
}

/// A playlist names its segments; a segment is its name's bytes.
async fn job_file(State(fake): State<Fake>, headers: HeaderMap, Path((id, file)): Path<(String, String)>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if !fake.running.lock().unwrap().contains(&id) {
        return error(StatusCode::NOT_FOUND, "job_not_found");
    }
    fake.readers.lock().unwrap().push(headers[transcoder_api::READER_HEADER].to_str().unwrap().to_owned());
    match file.as_str() {
        "594.ts" => error(StatusCode::INTERNAL_SERVER_ERROR, "no_sound"),
        "595.ts" => error(StatusCode::GATEWAY_TIMEOUT, "timeout"),
        "596.ts" => error(StatusCode::SERVICE_UNAVAILABLE, "busy"),
        "597.ts" => error(StatusCode::INTERNAL_SERVER_ERROR, "no_picture"),
        "598.ts" => error(StatusCode::INTERNAL_SERVER_ERROR, "ffmpeg_failed"),
        "master.m3u8" => ([("content-type", "application/vnd.apple.mpegurl")], "#EXTM3U\nindex.m3u8\n").into_response(),
        "index.m3u8" => (
            [("content-type", "application/vnd.apple.mpegurl")],
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n\
             #EXTINF:6.000,\n0.ts\n#EXT-X-ENDLIST\n",
        )
            .into_response(),
        name if name.ends_with(".ts") => ([("content-type", "video/mp2t")], format!("segment {name}")).into_response(),
        name if name.ends_with(".m4s") => {
            ([("content-type", "video/iso.segment")], format!("segment {name}")).into_response()
        }
        _ => error(StatusCode::NOT_FOUND, "not_found"),
    }
}

async fn touch_job(State(fake): State<Fake>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    if !fake.running.lock().unwrap().contains(&id) {
        return error(StatusCode::NOT_FOUND, "job_not_found");
    }
    if let Some(id) = headers.get("x-request-id") {
        fake.release_requests.lock().unwrap().push(id.to_str().unwrap().to_owned());
    }
    if let Some(gate) = &fake.hold_release {
        gate.wait().await;
        gate.wait().await;
    }
    *fake.touches.lock().unwrap() += 1;
    fake.touched.lock().unwrap().push(id);
    StatusCode::NO_CONTENT.into_response()
}

async fn hold(State(fake): State<Fake>, headers: HeaderMap) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    *fake.holds.lock().unwrap() += 1;
    StatusCode::NO_CONTENT.into_response()
}

async fn prefetch(State(fake): State<Fake>, headers: HeaderMap, Json(request): Json<PrefetchRequest>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    fake.prefetched.lock().unwrap().push((request.path, request.start_ms));
    if *fake.puts_off_reads.lock().unwrap() {
        return Json(Prefetched { skipped: Some("a playback is starting".into()), ..Prefetched::default() })
            .into_response();
    }
    Json(Prefetched { bytes: 4 << 20, ..Prefetched::default() }).into_response()
}

async fn keyframes(State(fake): State<Fake>, headers: HeaderMap, Json(request): Json<KeyframesRequest>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    fake.indexed.lock().unwrap().push(request.path);
    StatusCode::ACCEPTED.into_response()
}

/// A text track's cues, the first of them only when `partial`; or a
/// subtitle file's (`stream_index` left out), whole.
async fn subtitles(State(fake): State<Fake>, headers: HeaderMap, Json(request): Json<SubtitleRequest>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    fake.subtitles.lock().unwrap().push(request.clone());
    if fake.unreadable_subtitles.lock().unwrap().iter().any(|end| request.path.ends_with(end.as_str())) {
        return error(StatusCode::SERVICE_UNAVAILABLE, "busy");
    }
    let a_file = request.stream_index.is_none() && request.path.ends_with(".srt");
    if request.stream_index != Some(2) && !a_file {
        return error(StatusCode::BAD_REQUEST, "bad_request");
    }
    let track = fake.tracks.lock().unwrap().iter().find(|(end, ..)| request.path.ends_with(end.as_str())).cloned();
    if let (Some((_, text, whole)), true) = (track, request.partial) {
        let complete = if whole { "1" } else { "0" };
        if fake.ignores_after {
            return ([("content-type", "text/vtt"), (SUBTITLES_COMPLETE_HEADER, complete)], text).into_response();
        }
        let after = usize::try_from(request.after).unwrap();
        let after_said = request.after.to_string();
        return (
            [
                ("content-type", "text/vtt"),
                (SUBTITLES_COMPLETE_HEADER, complete),
                (SUBTITLES_AFTER_HEADER, &after_said),
            ],
            text[after..].to_owned(),
        )
            .into_response();
    }
    let complete = if request.partial { "0" } else { "1" };
    (
        [("content-type", "text/vtt"), (SUBTITLES_COMPLETE_HEADER, complete)],
        "WEBVTT\n\n00:00.000 --> 00:01.000\nHello\n",
    )
        .into_response()
}

/// Seek previews of a file: one named `damaged` FFmpeg can't read, one
/// named `silent` has no video, one named `gone` is gone for now, one named
/// `flaky` can't be read the first time only, one named `dropped` is cut
/// short the first time and kept short, with 2 sheets, the next; any other
/// is an hour, a thumbnail every 10 seconds, 360 of them on 4 sheets, taking
/// two seconds for one named `slow`, and until [`Fake::released`] for one
/// named `held`.
async fn trickplay(State(fake): State<Fake>, headers: HeaderMap, Json(request): Json<TrickplayRequest>) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    fake.trickplays.lock().unwrap().push(request.clone());
    if request.path.contains("slow") {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    if request.path.contains("held") {
        fake.reading.lock().unwrap().push(TrickplayProgress { path: request.path.clone(), progress: 0.38 });
        let _ = fake.released.subscribe().wait_for(|released| *released).await;
        fake.reading.lock().unwrap().retain(|r| r.path != request.path);
    }
    let first = fake.trickplays.lock().unwrap().iter().filter(|r| r.path == request.path).count() == 1;
    if request.path.contains("damaged") || (request.path.contains("flaky") && first) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody {
                code: "ffmpeg_failed".into(),
                message: "Invalid data found when processing input".into(),
            }),
        )
            .into_response();
    }
    if request.path.contains("silent") {
        return error(StatusCode::BAD_REQUEST, "bad_request");
    }
    if request.path.contains("gone") {
        return error(StatusCode::NOT_FOUND, "not_found");
    }
    let dropped = request.path.contains("dropped");
    if dropped && first {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "internal");
    }
    let width = request.width.unwrap_or(320);
    Json(TrickplayInfo {
        id: "0123456789abcdef0123456789abcdef".into(),
        interval_ms: 10_000,
        width,
        height: width * 9 / 16,
        columns: 10,
        rows: 10,
        count: 360,
        sheets: if dropped { 2 } else { 4 },
        cut_short: dropped,
        version: fake.trickplay_version,
    })
    .into_response()
}

async fn trickplay_progress(State(fake): State<Fake>, headers: HeaderMap) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    Json(fake.reading.lock().unwrap().clone()).into_response()
}

async fn trickplay_sheet(
    State(fake): State<Fake>,
    headers: HeaderMap,
    Path((_, file)): Path<(String, String)>,
) -> Response {
    if !fake.allows(&headers) {
        return error(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    match file.strip_suffix(".jpg").and_then(|n| n.parse::<u32>().ok()).filter(|n| *n < 4) {
        Some(n) => ([("content-type", "image/jpeg")], sheet(n)).into_response(),
        None => error(StatusCode::NOT_FOUND, "not_found"),
    }
}
