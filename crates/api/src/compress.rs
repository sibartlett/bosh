//! Compression ([api.md](../../../specs/api.md#caching)): which encoding a
//! request accepts, and gzip for the API's larger JSON answers. The web
//! client's files are compressed when it's built ([`crate::web`]).
//!
//! Only answers that are whole when they're made are compressed, so a
//! stream (the event stream, logs followed, media) is never held back, and
//! only the browsing routes', which carry no secret: compressing a secret
//! beside something a request reflects (a search's words) would let one
//! who sees the answers' sizes guess it, a byte at a time (BREACH).

use std::io::Write;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use flate2::Compression;
use flate2::write::GzEncoder;
use http_body::Body as _;
use jobs::{CpuError, CpuPool};
use tokio::sync::{Mutex, Semaphore};

/// Below this, compressing saves less than it costs.
const AT_LEAST: u64 = 1024;
/// Above this, an answer is sent as it is rather than held twice.
const AT_MOST: u64 = 8 * 1024 * 1024;
/// Fast, for a modest server's processor: most of what gzip saves on JSON.
const LEVEL: u32 = 4;

/// The content codings the web client's files and the API's answers come in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coding {
    Brotli,
    Gzip,
}

impl Coding {
    /// Its name in `Content-Encoding`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Coding::Brotli => "br",
            Coding::Gzip => "gzip",
        }
    }
}

/// How much `Accept-Encoding` wants `coding`, 0 to 1000; 0 when it isn't
/// accepted. A coding not named takes `*`'s weight, or none.
fn weight(headers: &HeaderMap, coding: &str) -> u16 {
    let mut named = None;
    let mut any = None;
    for value in headers.get_all(header::ACCEPT_ENCODING) {
        let Ok(value) = value.to_str() else { continue };
        for part in value.split(',') {
            let mut pieces = part.split(';');
            let name = pieces.next().unwrap_or_default().trim();
            let q = pieces
                .filter_map(|param| param.trim().strip_prefix("q=").or_else(|| param.trim().strip_prefix("Q=")))
                .find_map(quality)
                .unwrap_or(1000);
            if name.eq_ignore_ascii_case(coding) || (coding == "gzip" && name.eq_ignore_ascii_case("x-gzip")) {
                named = Some(named.map_or(q, |was: u16| was.max(q)));
            } else if name == "*" {
                any = Some(q);
            }
        }
    }
    named.or(any).unwrap_or(0)
}

/// A `q` value, as thousandths.
fn quality(text: &str) -> Option<u16> {
    let value: f32 = text.trim().parse().ok()?;
    (0.0..=1.0).contains(&value).then(|| (value * 1000.0).round() as u16)
}

/// The coding to send, of those `offered`, by the request's
/// `Accept-Encoding`: the one it wants most; brotli on a tie, as smaller.
pub fn chosen(headers: &HeaderMap, offered: &[Coding]) -> Option<Coding> {
    let mut best: Option<(Coding, u16)> = None;
    for &coding in [Coding::Brotli, Coding::Gzip].iter().filter(|c| offered.contains(c)) {
        let q = weight(headers, coding.name());
        if q > 0 && best.is_none_or(|(_, was)| q > was) {
            best = Some((coding, q));
        }
    }
    best.map(|(coding, _)| coding)
}

/// Adds `Accept-Encoding` to an answer's `Vary`, once.
pub fn vary(headers: &mut HeaderMap) {
    let has = headers.get_all(header::VARY).iter().any(|value| {
        value.to_str().is_ok_and(|v| {
            v.split(',').any(|name| name.trim().eq_ignore_ascii_case("accept-encoding") || name.trim() == "*")
        })
    });
    if !has {
        headers.append(header::VARY, HeaderValue::from_static("accept-encoding"));
    }
}

/// The API's routes whose answers are compressed, each matched whole
/// (`{}` is one segment): what browsing reads, which is most of what's
/// sent, and carries no secret (no keys, tokens, codes, sessions or stream
/// addresses). A route added later, even beside these, stays as it is
/// until it's listed here.
const COMPRESSED: [&str; 31] = [
    "/api/v1/home",
    "/api/v1/requests/rows",
    "/api/v1/requests/rows/{}",
    "/api/v1/libraries",
    "/api/v1/libraries/{}/works",
    "/api/v1/libraries/{}/home",
    "/api/v1/libraries/{}/rows",
    "/api/v1/libraries/{}/collections",
    "/api/v1/libraries/{}/box-sets",
    "/api/v1/libraries/{}/genres",
    "/api/v1/works/{}",
    "/api/v1/works/{}/collections",
    "/api/v1/works/{}/box-set",
    "/api/v1/works/{}/playlists",
    "/api/v1/shows/{}",
    "/api/v1/shows/{}/seasons/{}",
    "/api/v1/people/{}",
    "/api/v1/search",
    "/api/v1/search/collections",
    "/api/v1/my-list",
    "/api/v1/collections/{}",
    "/api/v1/collections/{}/works",
    "/api/v1/playlists",
    "/api/v1/playlists/{}",
    "/api/v1/playlists/{}/entries",
    "/api/v1/box-sets/{}",
    "/api/v1/rows/home",
    "/api/v1/live/guide",
    "/api/v1/live/channels",
    "/api/v1/live/start",
    "/api/v1/live/groups",
];

/// Whether `path` is the route `pattern`, segment by segment.
fn is_route(pattern: &str, path: &str) -> bool {
    let mut wanted = pattern.split('/');
    let mut given = path.split('/');
    loop {
        match (wanted.next(), given.next()) {
            (None, None) => return true,
            (Some("{}"), Some(part)) if !part.is_empty() => {}
            (Some(want), Some(part)) if want == part => {}
            _ => return false,
        }
    }
}

/// Whether an API answer to `method` at `path` may be compressed.
pub fn may_compress(method: &Method, path: &str) -> bool {
    *method == Method::GET && COMPRESSED.iter().any(|pattern| is_route(pattern, path))
}

/// Above this, gzipping takes long enough to go to a background thread
/// ([`Gzips`]) rather than hold an async one. Below it, a few milliseconds
/// even on a Raspberry Pi's core (gzip's fast levels run at tens of MB/s),
/// it's done at once.
const IN_THE_BACKGROUND: usize = 128 * 1024;

/// The most large answers gzipped at once.
const AT_ONCE: usize = 2;

/// How long a large answer waits for its turn before it's sent as it is, so
/// a rush of them holds nobody's page: long enough for the few ahead of it on
/// a modest server, as a slow link takes longer over the whole answer, and
/// short enough for a fast one, which hardly gains from the gzip.
const WAITS_FOR: Duration = Duration::from_secs(1);

/// The turns large answers take to be gzipped, apart from the processor
/// pool's queue, where someone's page would wait behind a scan's pictures
/// ([practices.md](../../../specs/practices.md#rust)).
pub struct Gzips {
    pub turns: Arc<Semaphore>,
}

impl Gzips {
    /// [`AT_ONCE`], and never more than `processors`.
    pub fn new(processors: usize) -> Self {
        Self { turns: Arc::new(Semaphore::new(processors.clamp(1, AT_ONCE))) }
    }

    /// `bytes`, gzipped on a background thread once it's their turn; `None`
    /// when none comes within [`WAITS_FOR`]. Dropped while they wait (the
    /// browser went away), they never are; the turn is held to the gzip's
    /// end, even if its caller goes meanwhile.
    async fn gzip(&self, bytes: Bytes) -> Option<Vec<u8>> {
        let turn = tokio::time::timeout(WAITS_FOR, self.turns.clone().acquire_owned()).await.ok()?.ok()?;
        let zipped = tokio::task::spawn_blocking(move || {
            let _turn = turn;
            gzip(&bytes)
        });
        zipped.await.ok().flatten()
    }
}

fn gzip(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::with_capacity(bytes.len() / 4), Compression::new(LEVEL));
    encoder.write_all(bytes).and_then(|()| encoder.finish()).ok().filter(|zipped| zipped.len() < bytes.len())
}

/// A JSON document that stays the same while the server runs, made when
/// first asked for, gzipped when first asked for so, and kept.
pub struct Fixed {
    make: fn() -> String,
    /// Kept by the thread that makes it, whoever still waits.
    plain: Arc<OnceLock<Bytes>>,
    /// Held by that thread until it's made, so that no other is taken to
    /// wait for it, even once the request it's made for goes away.
    making: Arc<Mutex<()>>,
    zipped: OnceLock<Bytes>,
}

impl Fixed {
    pub fn new(make: fn() -> String) -> Self {
        Self { make, plain: Arc::default(), making: Arc::default(), zipped: OnceLock::new() }
    }

    /// The document. The first who asks has it made, on a background
    /// thread; those who ask meanwhile wait. Once that began, it's made and
    /// kept even if whoever asked goes away. An error when making it
    /// panics: the next tries again.
    async fn made(&self, cpu: &CpuPool) -> Result<Bytes, CpuError> {
        if let Some(kept) = self.plain.get() {
            return Ok(kept.clone());
        }
        let making = self.making.clone().lock_owned().await;
        if let Some(kept) = self.plain.get() {
            return Ok(kept.clone());
        }
        let (plain, make) = (self.plain.clone(), self.make);
        cpu.run_soon(move || {
            let _making = making;
            // Boxed, so it's kept without its buffer's spare room.
            plain.get_or_init(|| make().into_bytes().into_boxed_slice().into()).clone()
        })
        .await
    }

    /// The answer to `request`, gzipped if it accepts that. The first
    /// gzipped takes a turn of `large`'s, and is sent as it is when none
    /// comes.
    pub async fn answer(&self, request: &HeaderMap, cpu: &CpuPool, large: &Gzips) -> Result<Response, CpuError> {
        let plain = self.made(cpu).await?;
        let zipped = match self.zipped.get() {
            _ if chosen(request, &[Coding::Gzip]).is_none() => None,
            Some(kept) => Some(kept.clone()),
            None => {
                let made = large.gzip(plain.clone()).await;
                // Boxed too.
                made.map(|zipped| self.zipped.get_or_init(|| zipped.into_boxed_slice().into()).clone())
            }
        };
        let gzip = zipped.is_some().then_some([(header::CONTENT_ENCODING, "gzip")]);
        let body = zipped.unwrap_or(plain);
        let headers = [(header::CONTENT_TYPE, "application/json"), (header::VARY, "accept-encoding")];
        Ok((headers, gzip, body).into_response())
    }
}

/// `response`, gzipped when the request accepts it and it's JSON, whole
/// (its length known) and at least [`AT_LEAST`]. A large one takes a turn
/// of `large`'s.
pub async fn json(response: Response, request: &HeaderMap, large: &Gzips) -> Response {
    let json =
        response.headers().get(header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"application/json"));
    if !json || response.headers().contains_key(header::CONTENT_ENCODING) {
        return response;
    }
    if matches!(response.status(), StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED) {
        return response;
    }
    // A body still being made (a stream) has no exact length: sent as it comes.
    let length = response.body().size_hint().exact();
    let (mut parts, body) = response.into_parts();
    vary(&mut parts.headers);
    let Some(length) = length.filter(|n| (AT_LEAST..=AT_MOST).contains(n)) else {
        return Response::from_parts(parts, body);
    };
    if chosen(request, &[Coding::Gzip]).is_none() {
        return Response::from_parts(parts, body);
    }
    let Ok(bytes) = axum::body::to_bytes(body, usize::try_from(length).unwrap_or(usize::MAX)).await else {
        // Its body failed as it was read: it couldn't have been sent either.
        return Response::from_parts(parts, Body::empty());
    };
    let zipped = if bytes.len() > IN_THE_BACKGROUND { large.gzip(bytes.clone()).await } else { gzip(&bytes) };
    let Some(zipped) = zipped else { return Response::from_parts(parts, Body::from(bytes)) };
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
    Response::from_parts(parts, Body::from(zipped))
}
