use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, header};
use axum::response::{IntoResponse, Response};
use flate2::read::GzDecoder;
use futures_util::FutureExt;
use jobs::CpuPool;

use api::testing::compress::{Coding, Fixed, Gzips, chosen, json, may_compress, vary};

use super::accepting;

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
