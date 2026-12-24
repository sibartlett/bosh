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
pub(crate) enum Coding {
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
pub(crate) fn chosen(headers: &HeaderMap, offered: &[Coding]) -> Option<Coding> {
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
pub(crate) fn vary(headers: &mut HeaderMap) {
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
const COMPRESSED: [&str; 30] = [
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
pub(crate) fn may_compress(method: &Method, path: &str) -> bool {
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
pub(crate) struct Gzips {
    turns: Arc<Semaphore>,
}

impl Gzips {
    /// [`AT_ONCE`], and never more than `processors`.
    pub(crate) fn new(processors: usize) -> Self {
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
pub(crate) struct Fixed {
    make: fn() -> String,
    /// Kept by the thread that makes it, whoever still waits.
    plain: Arc<OnceLock<Bytes>>,
    /// Held by that thread until it's made, so that no other is taken to
    /// wait for it, even once the request it's made for goes away.
    making: Arc<Mutex<()>>,
    zipped: OnceLock<Bytes>,
}

impl Fixed {
    pub(crate) fn new(make: fn() -> String) -> Self {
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
    pub(crate) async fn answer(&self, request: &HeaderMap, cpu: &CpuPool, large: &Gzips) -> Result<Response, CpuError> {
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
pub(crate) async fn json(response: Response, request: &HeaderMap, large: &Gzips) -> Response {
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

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use flate2::read::GzDecoder;
    use futures_util::FutureExt;

    use super::*;

    fn accepting(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_str(value).unwrap());
        headers
    }

    #[test]
    fn the_coding_wanted_most_is_chosen() {
        let both = [Coding::Brotli, Coding::Gzip];
        assert_eq!(chosen(&accepting("gzip, deflate, br, zstd"), &both), Some(Coding::Brotli));
        assert_eq!(chosen(&accepting("gzip, deflate"), &both), Some(Coding::Gzip));
        assert_eq!(chosen(&accepting("br;q=0, gzip"), &both), Some(Coding::Gzip));
        assert_eq!(chosen(&accepting("br;q=0.5, gzip;q=0.8"), &both), Some(Coding::Gzip));
        assert_eq!(chosen(&accepting("*"), &both), Some(Coding::Brotli));
        assert_eq!(chosen(&accepting("*;q=0, gzip"), &both), Some(Coding::Gzip));
        assert_eq!(chosen(&accepting("identity"), &both), None);
        assert_eq!(chosen(&accepting("gzip;q=0"), &[Coding::Gzip]), None);
        assert_eq!(chosen(&accepting("br"), &[Coding::Gzip]), None);
        assert_eq!(chosen(&HeaderMap::new(), &both), None);
    }

    #[test]
    fn vary_is_added_once() {
        let mut headers = HeaderMap::new();
        vary(&mut headers);
        vary(&mut headers);
        assert_eq!(headers.get_all(header::VARY).iter().count(), 1);
        let mut other = HeaderMap::new();
        other.insert(header::VARY, HeaderValue::from_static("origin"));
        vary(&mut other);
        assert_eq!(other.get_all(header::VARY).iter().count(), 2);
    }

    #[test]
    fn only_browsings_answers_are_compressed() {
        assert!(may_compress(&Method::GET, "/api/v1/home"));
        assert!(may_compress(&Method::GET, "/api/v1/libraries/abc/works"));
        assert!(may_compress(&Method::GET, "/api/v1/works/abc"));
        assert!(may_compress(&Method::GET, "/api/v1/shows/abc/seasons/2"));
        assert!(!may_compress(&Method::GET, "/api/v1/works/abc/previews"), "addresses of its sheets");
        assert!(!may_compress(&Method::GET, "/api/v1/works/abc/download-link"), "a route not listed");
        assert!(!may_compress(&Method::GET, "/api/v1/live/guides"), "matched whole");
        assert!(!may_compress(&Method::GET, "/api/v1/works/"), "a segment is never empty");
        assert!(!may_compress(&Method::GET, "/api/v1/libraries/abc"));
        assert!(!may_compress(&Method::POST, "/api/v1/home"));
        for secret in ["/api/v1/auth/setup/keys", "/api/v1/me", "/api/v1/account/apps", "/api/v1/server/backups"] {
            assert!(!may_compress(&Method::GET, secret), "{secret}");
        }
        assert!(!may_compress(&Method::GET, "/api/v1/events"));
    }

    fn turns() -> Gzips {
        Gzips::new(1)
    }

    const LARGE: usize = 300_000;

    #[tokio::test]
    async fn a_very_large_answer_is_gzipped_too() {
        let plain = bytes(json_answer(LARGE)).await;
        let zipped = json(json_answer(LARGE), &accepting("gzip"), &turns()).await;
        assert_eq!(zipped.headers()[header::CONTENT_ENCODING], "gzip");
        let mut back = Vec::new();
        GzDecoder::new(&bytes(zipped).await[..]).read_to_end(&mut back).unwrap();
        assert_eq!(back, plain);
    }

    /// A runtime with one async thread, the test's own, and how many
    /// threads it started: each a background one.
    fn counting_threads() -> (tokio::runtime::Runtime, Arc<AtomicUsize>) {
        let started = Arc::new(AtomicUsize::new(0));
        let count = started.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .on_thread_start(move || _ = count.fetch_add(1, Ordering::SeqCst))
            .build()
            .unwrap();
        (runtime, started)
    }

    #[test]
    fn only_large_answers_go_to_a_background_thread() {
        let (runtime, started) = counting_threads();
        runtime.block_on(async {
            let zipped = json(json_answer(8000), &accepting("gzip"), &turns()).await;
            assert!(zipped.headers().contains_key(header::CONTENT_ENCODING));
            assert_eq!(started.load(Ordering::SeqCst), 0, "a small one is gzipped at once");
            let zipped = json(json_answer(LARGE), &accepting("gzip"), &turns()).await;
            assert!(zipped.headers().contains_key(header::CONTENT_ENCODING));
            assert_eq!(started.load(Ordering::SeqCst), 1, "a large one, on a background thread");
        });
    }

    #[test]
    fn a_large_answer_nobody_waits_for_any_more_is_never_gzipped() {
        let (runtime, started) = counting_threads();
        runtime.block_on(async {
            let large = turns();
            let busy = large.turns.clone().acquire_owned().await.unwrap();
            let headers = accepting("gzip");
            let mut waiting = Box::pin(json(json_answer(LARGE), &headers, &large));
            assert!((&mut waiting).now_or_never().is_none(), "it waits its turn");
            // The browser goes, and then a turn is free.
            drop(waiting);
            drop(busy);
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(started.load(Ordering::SeqCst), 0, "nothing was gzipped");
            let next = json(json_answer(LARGE), &headers, &large).await;
            assert!(next.headers().contains_key(header::CONTENT_ENCODING), "the next one has the turn");
        });
    }

    #[tokio::test(start_paused = true)]
    async fn a_large_answer_with_no_turn_soon_is_sent_as_it_is() {
        let large = turns();
        let _busy = large.turns.clone().acquire_owned().await.unwrap();
        let answer = json(json_answer(LARGE), &accepting("gzip"), &large).await;
        assert!(answer.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(answer.headers()[header::VARY], "accept-encoding");
        assert_eq!(bytes(answer).await, bytes(json_answer(LARGE)).await, "whole");
    }

    #[tokio::test]
    async fn a_document_is_made_once_when_first_asked_for_and_holds_up_nothing_else() {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        static GO_ON: std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>> = std::sync::Mutex::new(None);
        let (go_on, wait) = std::sync::mpsc::channel();
        *GO_ON.lock().unwrap() = Some(wait);
        let document = Fixed::new(|| {
            // The first time, it can't be made.
            assert!(MADE.fetch_add(1, Ordering::SeqCst) > 0, "a fault, on purpose");
            GO_ON.lock().unwrap().take().unwrap().recv().unwrap();
            json_text(20)
        });
        let (cpu, large, headers) = (CpuPool::new(2), turns(), HeaderMap::new());
        assert_eq!(MADE.load(Ordering::SeqCst), 0, "nobody asked yet");
        assert!(document.answer(&headers, &cpu, &large).await.is_err());

        // Tried again. This runtime has one thread: held up, it would never
        // get to letting the document be made. Of the two background threads,
        // those who ask take one, whoever went away before them, and what
        // was begun is kept.
        let ask = || async { bytes(document.answer(&headers, &cpu, &large).await.unwrap()).await };
        for others in ["the first", "those after they went away"] {
            let free = async {
                while MADE.load(Ordering::SeqCst) < 2 {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                cpu.run_soon(|| ()).await.unwrap();
            };
            tokio::select! {
                biased;
                _ = async { tokio::join!(ask(), ask()) } => panic!("it isn't made yet"),
                free = tokio::time::timeout(Duration::from_secs(30), free) => {
                    assert!(free.is_ok(), "{others} leave a thread free");
                }
            }
        }
        let (first, meanwhile, ()) = tokio::join!(ask(), ask(), async { go_on.send(()).unwrap() });
        assert_eq!((&first[..], &meanwhile[..]), (json_text(20).as_bytes(), json_text(20).as_bytes()));
        assert_eq!(ask().await, first);
        assert_eq!(MADE.load(Ordering::SeqCst), 2, "once for all of them");
    }

    #[tokio::test]
    async fn a_document_that_stays_the_same_is_gzipped_once() {
        let document = Fixed::new(|| json_text(LARGE));
        let cpu = CpuPool::new(1);
        let large = turns();
        // No turn: as it is, and nothing's kept.
        document.answer(&HeaderMap::new(), &cpu, &large).await.unwrap();
        tokio::time::pause();
        let busy = large.turns.clone().acquire_owned().await.unwrap();
        let plain = document.answer(&accepting("gzip"), &cpu, &large).await.unwrap();
        assert!(plain.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(bytes(plain).await, json_text(LARGE).as_bytes());
        drop(busy);
        tokio::time::resume();
        let first = document.answer(&accepting("gzip"), &cpu, &large).await.unwrap();
        assert_eq!(first.headers()[header::CONTENT_ENCODING], "gzip");
        let first = bytes(first).await;
        let mut back = Vec::new();
        GzDecoder::new(&first[..]).read_to_end(&mut back).unwrap();
        assert_eq!(back, json_text(LARGE).as_bytes());

        // Kept: the next needs no turn.
        let _busy = large.turns.clone().acquire_owned().await.unwrap();
        let next = document.answer(&accepting("gzip"), &cpu, &large).now_or_never().expect("it was gzipped again");
        let next = next.unwrap();
        assert_eq!(next.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(next.headers()[header::VARY], "accept-encoding");
        assert_eq!(bytes(next).await, first);
        let unasked = document.answer(&HeaderMap::new(), &cpu, &large).await.unwrap();
        assert!(unasked.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(unasked.headers()[header::VARY], "accept-encoding");
        assert_eq!(bytes(unasked).await, json_text(LARGE).as_bytes());
    }

    fn json_text(size: usize) -> String {
        format!("[{}]", vec!["\"same words again\""; size / 19].join(","))
    }

    fn json_answer(size: usize) -> Response {
        ([(header::CONTENT_TYPE, "application/json")], json_text(size)).into_response()
    }

    async fn bytes(response: Response) -> Vec<u8> {
        axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap().to_vec()
    }

    #[tokio::test]
    async fn a_large_json_answer_is_gzipped() {
        let plain = bytes(json_answer(8000)).await;
        let zipped = json(json_answer(8000), &accepting("gzip, br"), &turns()).await;
        assert_eq!(zipped.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(zipped.headers()[header::VARY], "accept-encoding");
        let body = bytes(zipped).await;
        assert!(body.len() < plain.len() / 4);
        let mut back = Vec::new();
        GzDecoder::new(&body[..]).read_to_end(&mut back).unwrap();
        assert_eq!(back, plain);
    }

    #[tokio::test]
    async fn others_are_sent_as_they_are() {
        let small = json(json_answer(200), &accepting("gzip"), &turns()).await;
        assert!(small.headers().get(header::CONTENT_ENCODING).is_none());
        assert_eq!(small.headers()[header::VARY], "accept-encoding");

        let unasked = json(json_answer(8000), &HeaderMap::new(), &turns()).await;
        assert!(unasked.headers().get(header::CONTENT_ENCODING).is_none());

        let text = ([(header::CONTENT_TYPE, "image/jpeg")], vec![0u8; 8000]).into_response();
        let text = json(text, &accepting("gzip"), &turns()).await;
        assert!(text.headers().get(header::CONTENT_ENCODING).is_none());
        assert!(text.headers().get(header::VARY).is_none());

        // A stream's length isn't known: it goes as it comes.
        let stream = futures_util::stream::iter([Ok::<_, std::io::Error>(axum::body::Bytes::from(vec![b' '; 8000]))]);
        let streamed = ([(header::CONTENT_TYPE, "application/json")], Body::from_stream(stream)).into_response();
        let streamed = json(streamed, &accepting("gzip"), &turns()).await;
        assert!(streamed.headers().get(header::CONTENT_ENCODING).is_none());
    }
}
