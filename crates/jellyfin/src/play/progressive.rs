//! A Moonfin download belongs to one HTTP response. The queue shares the
//! file, never the authorization or the play session used to follow it.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Method, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use futures_util::stream;
use playback::downloads::progressive::{Budget, Encoding, Observer, Output, Reader, ReaderAccess};
use playback::downloads::{DownloadError, State};
use serde_json::{Value, json};
use uuid::Uuid;

use super::Reported;
use crate::client::Q;
use crate::items::TICKS_PER_MS;
use crate::{Caller, Client, Jellyfin, JfError, JfResult, MaybeCaller};

/// The longest without bytes. They come 12 s of the video or so at a time,
/// which takes a slow server minutes, and not at all while others are made.
const WAIT: Duration = Duration::from_secs(600);
const INVALID: JfError = JfError::Validation(&["stream"]);

/// Moonfin also uses Static=false for Home previews, with a numeric
/// session and no container. Downloads name the container and a UUID.
/// Recognize an incomplete request even if one of those fields is absent.
pub(super) fn requested(q: &Q) -> bool {
    q.first("Static").is_some()
        && (q.flag("Static") != Some(true) || q.repeated("Static"))
        && (q.first("container").is_some() || q.get("PlaySessionId").is_some_and(|s| Uuid::try_parse(s).is_ok()))
        && ["videoCodec", "audioCodec", "videoBitRate", "audioBitRate", "maxWidth"].iter().any(|k| q.first(k).is_some())
}

const PARAMETERS: &[&str] = &[
    "Static",
    "MediaSourceId",
    "DeviceId",
    "PlaySessionId",
    "api_key",
    "apikey",
    "videoCodec",
    "audioCodec",
    "videoBitRate",
    "audioBitRate",
    "maxWidth",
    "container",
    "audioChannels",
    "AudioStreamIndex",
    "h264-profile",
    "h264-rangetype",
    "h264-videobitdepth",
    "h264-level",
    "hevc-rangetype",
    "hevc-videobitdepth",
    "av1-rangetype",
    "av1-videobitdepth",
];

fn settings(q: &Q) -> JfResult<(Budget, Option<u8>)> {
    let has = |key, value: &str| q.list(key).iter().any(|s| s.eq_ignore_ascii_case(value));
    let is = |key, value: &str| q.get(key).is_some_and(|s| s.eq_ignore_ascii_case(value));
    if !q.only(PARAMETERS)
        || (q.first("api_key").is_some() && q.first("apikey").is_some())
        || PARAMETERS.iter().any(|k| q.repeated(k))
        || !is("Static", "false")
        || !is("container", "mp4")
        || !has("videoCodec", "h264")
        || !is("audioCodec", "aac")
        || q.first("audioChannels").is_some_and(|v| v != "2")
        || q.first("h264-videobitdepth").is_some_and(|v| !matches!(v, "8" | "10"))
        || (q.first("h264-rangetype").is_some() && !has("h264-rangetype", "SDR"))
        || (q.first("h264-profile").is_some() && !has("h264-profile", "high"))
    {
        return Err(INVALID);
    }
    let level = q.first("h264-level").map(|v| v.parse::<u8>().map_err(|_| INVALID)).transpose()?;
    if level.is_some_and(|v| !matches!(v, 30..=32 | 40..=42 | 50..=52 | 60..=62)) {
        return Err(INVALID);
    }
    let number = |k| q.get(k).and_then(|n| n.parse::<u32>().ok()).ok_or(INVALID);
    let kbps = |k| {
        let rate = number(k)?;
        rate.is_multiple_of(1000).then_some(rate / 1000).ok_or(INVALID)
    };
    let budget =
        Budget { max_width: number("maxWidth")?, video_kbps: kbps("videoBitRate")?, audio_kbps: kbps("audioBitRate")? };
    Ok((budget, level))
}

fn access(jf: &Jellyfin, caller: &Caller, credential: String) -> ReaderAccess {
    let accounts = jf.inner.accounts.clone();
    let token = &caller.token;
    let (account, profile, session) = (token.account, token.profile, token.id);
    let sign_in = Arc::new((credential, token.device_id.clone()));
    ReaderAccess {
        account,
        profile,
        device: caller.app_device,
        seer: jf.inner.seer.clone(),
        valid: Arc::new(move || {
            // A fresh login can rotate the bearer while keeping the sign-in id.
            let (accounts, sign_in) = (accounts.clone(), sign_in.clone());
            Box::pin(async move {
                matches!(accounts.jellyfin_token_checked(&sign_in.0).await, Ok(Some(t))
                    if t.id == session && t.account == account && t.profile == profile && t.device_id == sign_in.1)
            })
        }),
    }
}

pub(super) async fn download(
    jf: &Jellyfin,
    caller: MaybeCaller,
    id: &str,
    q: &Q,
    method: &Method,
    headers: &HeaderMap,
) -> JfResult<Response> {
    let caller = caller.0.ok_or(JfError::Unauthorized)?;
    let token = &caller.token;
    let client = Client::of(headers);
    if !caller.downloads()
        || !caller.limits.playing.conversion
        || token.device_id.is_empty()
        || q.get("DeviceId") != Some(&token.device_id)
        || client.device_id.is_some_and(|id| id != token.device_id)
    {
        return Err(JfError::NotFound);
    }
    if method != Method::GET || headers.contains_key(header::RANGE) {
        return Err(INVALID);
    }
    let (budget, level) = settings(q)?;
    let play = q.get("PlaySessionId").filter(|s| Uuid::try_parse(s).is_ok()).ok_or(INVALID)?;
    if jf.plays().named(play, token.id, None).is_some() {
        return Err(INVALID);
    }
    let credential = client
        .token
        .or_else(|| q.get("api_key").or_else(|| q.get("apikey")).map(str::to_owned))
        .ok_or(JfError::Unauthorized)?;
    let item = jf.item_named(token.id, id).ok_or(JfError::NotFound)?;
    let catalog = &jf.inner.catalog;
    let work = catalog.work_to_play(&caller.limits.access, item.id).await?.ok_or(JfError::NotFound)?;
    let source = q.get("MediaSourceId").ok_or(INVALID)?;
    let copy = super::source_copy(jf, token.id, &work, source)
        .filter(|copy| item.copy.is_none_or(|id| id == copy.id))
        .ok_or(JfError::NotFound)?;
    let audio = match q.first("AudioStreamIndex") {
        Some(index) => Some(index.parse().map_err(|_| INVALID)?),
        None => {
            let language = work.original_language.as_deref();
            let media = copy.parts.first().and_then(|p| playback::offered::media(p, language)).ok_or(INVALID)?;
            let tracks = catalog.tracks_wanted(token.profile).await;
            playback::decide::audio_plays(&media, &tracks.audio.languages(language)).map(|s| s.index)
        }
    };
    let output = Output { work: item.id, copy: copy.id, encoding: Encoding::Budget(budget), audio };
    let downloads = jf.inner.downloads.get().ok_or(JfError::NotFound)?;
    let key = Key { session: token.id, device: caller.app_device, play: play.to_owned() };
    // Reserve the ID before queueing so a duplicate cannot start other work.
    let job = Arc::new(Job { observer: OnceLock::new(), duration: copy.duration, work: item.id });
    let registration = jf.inner.progressive.register(key, job.clone())?;
    let device = jf.app_device_open(token);
    jf.app_device_connected(token).await;
    let reader = downloads.progressive(access(jf, &caller, credential), output).await.map_err(|e| match e {
        DownloadError::NotFound => JfError::NotFound,
        DownloadError::NotOffered(_) => INVALID,
        DownloadError::LimitReached => JfError::TooMany(1),
        _ => JfError::Unavailable("play.streamNotMade".into()),
    })?;
    let _ = job.observer.set(reader.observer());
    let stream = stream::try_unfold(((registration, device), reader, level), |(guard, mut reader, limit)| async move {
        let piece = tokio::time::timeout(WAIT, next(&mut reader, limit)).await??;
        Ok::<_, io::Error>(piece.map(|bytes| (bytes, (guard, reader, None))))
    });
    Ok(([(header::CONTENT_TYPE, "video/mp4"), (header::CACHE_CONTROL, "private, no-store")], Body::from_stream(stream))
        .into_response())
}

// The encoder selects a level from the resulting dimensions and frame
// rate. Verify its actual AVC configuration record, including on cache hits.
// FFmpeg writes it in the initialization segment, before the first fragment.
async fn next(reader: &mut Reader, level: Option<u8>) -> io::Result<Option<Bytes>> {
    let mut init = Vec::new();
    loop {
        let piece = reader.next().await.map_err(io::Error::other)?;
        let Some(limit) = level else { return Ok(piece) };
        let Some(bytes) = piece else { return Err(io::ErrorKind::UnexpectedEof.into()) };
        let start = init.len().saturating_sub(7);
        if init.is_empty() {
            init = Vec::from(bytes);
        } else {
            init.extend_from_slice(&bytes);
        }
        if let Some(record) = init[start..].windows(8).find(|w| w.starts_with(b"avcC\x01")) {
            return if record[7] <= limit {
                Ok(Some(Bytes::from(init)))
            } else {
                Err(io::ErrorKind::InvalidData.into())
            };
        }
        if init.len() >= 256 * 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    session: Uuid,
    device: Uuid,
    play: String,
}

struct Job {
    observer: OnceLock<Observer>,
    duration: Option<i64>,
    work: Uuid,
}

#[derive(Default)]
struct Registry {
    active: HashMap<Key, Arc<Job>>,
    // Moonfin can send a final playback report *after* closing the download.
    recent: VecDeque<(Key, Uuid)>,
}

impl Registry {
    fn remember(&mut self, key: Key, work: Uuid) {
        if self.recent.len() == super::PLAYS_AT_MOST {
            self.recent.pop_front();
        }
        self.recent.push_back((key, work));
    }
}

#[derive(Clone, Default)]
pub(crate) struct Progress(Arc<Mutex<Registry>>);

struct Registration(Progress, Key);

impl Drop for Registration {
    fn drop(&mut self) {
        let mut jobs = self.0.lock();
        if let Some(job) = jobs.active.remove(&self.1) {
            jobs.remember(self.1.clone(), job.work);
        }
    }
}

impl Progress {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn register(&self, key: Key, job: Arc<Job>) -> JfResult<Registration> {
        let mut jobs = self.lock();
        if jobs.active.contains_key(&key) {
            return Err(INVALID);
        }
        jobs.active.insert(key.clone(), job);
        Ok(Registration(self.clone(), key))
    }

    pub(super) fn reported(
        &self,
        caller: &Caller,
        body: &crate::client::Body,
        work: Option<Uuid>,
        phase: Reported,
    ) -> bool {
        let (Some(play), Some(work)) = (body.str("PlaySessionId"), work) else { return false };
        if Uuid::try_parse(play).is_err() {
            return false;
        }
        let key = Key { session: caller.token.id, device: caller.app_device, play: play.to_owned() };
        let mut jobs = self.lock();
        // Moonfin can announce the download before opening the file, even
        // if that request will fail. Its own UUID has hyphens. PlaybackInfo
        // always gives the player an unhyphenated session ID.
        if phase == Reported::Started
            && caller.token.app.starts_with("Moonfin")
            && body.str("PlayMethod") == Some("Transcode")
            && play.len() == 36
        {
            jobs.remember(key, work);
            return true;
        }
        jobs.active.get(&key).is_some_and(|job| job.work == work)
            || jobs.recent.iter().rev().any(|(k, w)| k == &key && *w == work)
    }

    pub(crate) async fn mine(&self, caller: &Caller) -> Vec<Value> {
        let jobs: Vec<_> = self
            .lock()
            .active
            .iter()
            .filter(|(key, _)| key.session == caller.token.id && key.device == caller.app_device)
            .map(|(key, job)| (key.clone(), job.clone()))
            .collect();
        let mut rows = Vec::new();
        for (key, job) in jobs {
            let Some(observer) = job.observer.get() else { continue };
            let Ok(status) = observer.progress().await else { continue };
            if status.state != State::Converting || !self.lock().active.get(&key).is_some_and(|j| Arc::ptr_eq(&job, j))
            {
                continue;
            }
            let mut row = json!({"PlaySessionId": key.play});
            if let Some(ticks) = job.duration.filter(|d| *d > 0).and_then(|d| d.checked_mul(TICKS_PER_MS)) {
                row["RuntimeTicks"] = json!(ticks);
                if let Some(p) = status.progress {
                    row["CompletionPercentage"] = json!(p * 100.0);
                    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                    let position = (ticks as f64 * p).round() as i64;
                    row["PositionTicks"] = json!(position);
                    if let Some(start) = status.started.filter(|_| status.left_ms.is_some()) {
                        row["StartTime"] = json!(crate::users::iso(start));
                    }
                }
            }
            rows.push(row);
        }
        rows
    }
}
