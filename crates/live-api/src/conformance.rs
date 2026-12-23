//! The suite every provider passes (live.md#testing): lineups with dividers
//! and shared ids, a lease freeing its connection, a stream that stops, a
//! limit reached. A provider's tests give it a [`Fixture`] (the provider,
//! opened against a local fake of its service, and the fake's controls),
//! and call [`run`]. A new provider is done when it passes.

use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use integrations::BoxFuture;

use crate::{FeedId, LiveError, LiveProvider, Place, Quality, Tuned};

/// How long the suite waits for the fake to see a stream end.
const WAIT: Duration = Duration::from_secs(10);

/// A channel for the fake to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FakeChannel {
    pub name: &'static str,
    pub number: Option<&'static str>,
    pub group: Option<&'static str>,
    pub guide_id: Option<&'static str>,
}

/// A provider opened against a local fake of its service, and the fake's
/// controls.
pub trait Fixture: Send + Sync {
    /// The provider, open.
    fn provider(&self) -> Arc<dyn LiveProvider>;

    /// Whether the service can give two channels one guide id (IPTV can; a
    /// tuner's guide numbers are its own).
    fn shares_ids(&self) -> bool {
        true
    }

    /// Whether the service has groups (IPTV has; a tuner hasn't).
    fn has_groups(&self) -> bool {
        true
    }

    /// The fake lists `channels`, in order, from now on.
    fn set_lineup<'a>(&'a self, channels: &'a [FakeChannel]) -> BoxFuture<'a, ()>;

    /// The fake sends at most `limit` streams at once from now on, and
    /// refuses more as the service does.
    fn set_limit(&self, limit: u32);

    /// The streams the fake is sending now.
    fn streaming(&self) -> usize;

    /// The fake ends every stream it's sending, as a feed that stops.
    fn stop_streams(&self);
}

const DIVIDER: FakeChannel =
    FakeChannel { name: "##### UK #####", number: None, group: Some("UK| General"), guide_id: None };
const EAST: FakeChannel =
    FakeChannel { name: "BBC One East", number: Some("101"), group: Some("UK| General"), guide_id: Some("bbc1.uk") };
const WEST: FakeChannel =
    FakeChannel { name: "BBC One West", number: Some("102"), group: Some("UK| General"), guide_id: Some("bbc1.uk") };
const ITV: FakeChannel =
    FakeChannel { name: "ITV HD", number: Some("103"), group: Some("UK| General"), guide_id: Some("itv.uk") };

/// Runs the whole suite. Panics, saying what failed.
pub async fn run(fixture: &dyn Fixture) {
    let provider = fixture.provider();
    let feeds = lineups(fixture, &*provider).await;
    leases(fixture, &*provider, &feeds).await;
    stops(fixture, &*provider, &feeds).await;
    limits(fixture, &*provider, &feeds).await;
}

async fn lineups(fixture: &dyn Fixture, provider: &dyn LiveProvider) -> Vec<FeedId> {
    let west = if fixture.shares_ids() { WEST } else { FakeChannel { guide_id: Some("bbc1w.uk"), ..WEST } };
    fixture.set_lineup(&[DIVIDER, EAST, west, ITV]).await;
    let lineup = provider.lineup().await.unwrap_or_else(|err| panic!("the lineup: {err}"));
    let names: Vec<&str> = lineup.feeds.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, [DIVIDER.name, EAST.name, WEST.name, ITV.name], "the lineup, in order");
    let dividers: Vec<bool> = lineup.feeds.iter().map(|f| f.divider).collect();
    assert_eq!(dividers, [true, false, false, false], "the divider row is marked, and only it");
    let numbers: Vec<Option<&str>> = lineup.feeds[1..].iter().map(|f| f.number.as_deref()).collect();
    assert_eq!(numbers, [Some("101"), Some("102"), Some("103")], "the numbers");
    if fixture.shares_ids() {
        assert_eq!(lineup.feeds[1].guide_id.as_deref(), Some("bbc1.uk"), "East's guide id");
        assert_eq!(lineup.feeds[2].guide_id.as_deref(), Some("bbc1.uk"), "West shares East's guide id");
    } else {
        assert!(lineup.feeds[1].guide_id.is_some(), "a guide id");
    }
    assert_eq!(lineup.feeds[3].quality, Some(Quality::Hd), "the quality its name says");
    if fixture.has_groups() {
        assert!(lineup.feeds[1..].iter().all(|f| f.group.as_deref() == Some("UK| General")), "the groups, as named");
    }
    let ids: Vec<FeedId> = lineup.feeds.iter().map(|f| f.id.clone()).collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "each feed its own id, shared guide id or not");
    for id in &ids {
        assert!(!id.0.contains("://") && !id.0.contains('/'), "a feed's id is never an address: {id}");
    }
    let again = provider.lineup().await.unwrap_or_else(|err| panic!("the lineup again: {err}"));
    let ids_again: Vec<FeedId> = again.feeds.iter().map(|f| f.id.clone()).collect();
    assert_eq!(ids_again, ids, "ids stay across refreshes");

    // A channel added before the others keeps the others' ids.
    let added = FakeChannel { name: "Channel 4", number: Some("104"), group: Some("UK| General"), guide_id: None };
    fixture.set_lineup(&[added, DIVIDER, EAST, west, ITV]).await;
    let moved = provider.lineup().await.unwrap_or_else(|err| panic!("the lineup, one added: {err}"));
    let moved_ids: Vec<FeedId> = moved.feeds[1..].iter().map(|f| f.id.clone()).collect();
    assert_eq!(moved_ids, ids, "ids stay when the lineup's order changes");
    fixture.set_lineup(&[DIVIDER, EAST, west, ITV]).await;
    let _ = provider.lineup().await;
    ids
}

/// Reads from `tuned` until it has given some bytes.
async fn first_bytes(tuned: &mut Tuned) {
    let stream = tuned.stream.as_mut().unwrap_or_else(|| panic!("a proxied feed comes with its stream"));
    let chunk = tokio::time::timeout(WAIT, stream.next()).await.unwrap_or_else(|_| panic!("no bytes in time"));
    match chunk {
        Some(Ok(bytes)) => assert!(!bytes.is_empty(), "empty bytes"),
        other => panic!("the stream gave {other:?}"),
    }
}

/// Waits until the fake sends `count` streams.
async fn until_streaming(fixture: &dyn Fixture, count: usize, what: &str) {
    let waited = tokio::time::timeout(WAIT, async {
        while fixture.streaming() != count {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(waited.is_ok(), "{what}: the fake sends {} streams, not {count}", fixture.streaming());
}

async fn tune(provider: &dyn LiveProvider, feed: &FeedId) -> Tuned {
    provider.tune(feed, None, &Place::default()).await.unwrap_or_else(|err| panic!("tuning {feed}: {err}"))
}

async fn leases(fixture: &dyn Fixture, provider: &dyn LiveProvider, feeds: &[FeedId]) {
    fixture.set_limit(2);
    let mut tuned = tune(provider, &feeds[1]).await;
    first_bytes(&mut tuned).await;
    until_streaming(fixture, 1, "a feed tuned").await;
    let status = provider.connections().await.unwrap_or_else(|err| panic!("the connections: {err}"));
    if let Some(in_use) = status.in_use {
        assert!(in_use >= 1, "a lease held is a connection in use");
    }
    drop(tuned);
    until_streaming(fixture, 0, "a lease dropped").await;
    let status = provider.connections().await.unwrap_or_else(|err| panic!("the connections: {err}"));
    assert_eq!(status.in_use.unwrap_or(0), 0, "a lease dropped frees its connection");

    // The lease alone ends the stream, whoever holds the bytes.
    let mut tuned = tune(provider, &feeds[2]).await;
    first_bytes(&mut tuned).await;
    let Tuned { stream, lease, .. } = tuned;
    drop(lease);
    until_streaming(fixture, 0, "the lease dropped, the stream kept").await;
    let rest: Vec<_> = tokio::time::timeout(WAIT, stream.unwrap_or_else(|| panic!("a stream")).collect::<Vec<_>>())
        .await
        .unwrap_or_else(|_| panic!("a stream whose lease was dropped didn't end"));
    assert!(rest.len() < 1_000, "a stream whose lease was dropped ends");
}

async fn stops(fixture: &dyn Fixture, provider: &dyn LiveProvider, feeds: &[FeedId]) {
    let mut tuned = tune(provider, &feeds[3]).await;
    first_bytes(&mut tuned).await;
    fixture.stop_streams();
    let stream = tuned.stream.as_mut().unwrap_or_else(|| panic!("a stream"));
    let ended = tokio::time::timeout(WAIT, async {
        loop {
            match stream.next().await {
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return,
            }
        }
    })
    .await;
    assert!(ended.is_ok(), "a stream the provider stopped ends");
    drop(tuned);
    until_streaming(fixture, 0, "a stopped stream dropped").await;
}

async fn limits(fixture: &dyn Fixture, provider: &dyn LiveProvider, feeds: &[FeedId]) {
    fixture.set_limit(1);
    let mut first = tune(provider, &feeds[1]).await;
    first_bytes(&mut first).await;
    match provider.tune(&feeds[3], None, &Place::default()).await {
        Err(LiveError::Limited) => {}
        Err(err) => panic!("a second feed past the limit: {err}, not Limited"),
        Ok(_) => panic!("a second feed past the limit tuned"),
    }
    drop(first);
    until_streaming(fixture, 0, "the first dropped").await;
    let mut second = tune(provider, &feeds[3]).await;
    first_bytes(&mut second).await;
    drop(second);
    until_streaming(fixture, 0, "the second dropped").await;
    assert!(
        matches!(
            provider.tune(&FeedId("no-such-feed".into()), None, &Place::default()).await,
            Err(LiveError::NotFound)
        ),
        "a feed not in the lineup"
    );
}

/// The streams a fake service sends: how many at once it allows, how many
/// it's sending, and ending them all. Each stream counts itself until it's
/// dropped, as a fake's server drops it when its reader goes.
#[derive(Clone, Default)]
pub struct FakeStreams {
    inner: Arc<FakeStreamsInner>,
}

#[derive(Default)]
struct FakeStreamsInner {
    limit: std::sync::atomic::AtomicUsize,
    sending: std::sync::atomic::AtomicUsize,
    /// Bumped to end every stream sending now.
    stops: std::sync::atomic::AtomicUsize,
}

/// One stream sending, counted until dropped.
struct Sending(Arc<FakeStreamsInner>);

impl Drop for Sending {
    fn drop(&mut self) {
        self.0.sending.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

impl FakeStreams {
    pub fn new(limit: usize) -> Self {
        let streams = Self::default();
        streams.set_limit(limit);
        streams
    }

    pub fn set_limit(&self, limit: usize) {
        self.inner.limit.store(limit, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn sending(&self) -> usize {
        self.inner.sending.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn stop_all(&self) {
        self.inner.stops.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    /// A new stream of MPEG-TS-sized packets, every 20 ms until it's
    /// stopped or dropped; `None` when the limit is reached.
    pub fn start(&self) -> Option<futures_util::stream::BoxStream<'static, Result<bytes::Bytes, std::io::Error>>> {
        use std::sync::atomic::Ordering;
        let inner = self.inner.clone();
        let mut sending = inner.sending.load(Ordering::SeqCst);
        loop {
            if sending >= inner.limit.load(Ordering::SeqCst) {
                return None;
            }
            match inner.sending.compare_exchange(sending, sending + 1, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => break,
                Err(now) => sending = now,
            }
        }
        let stops = inner.stops.load(Ordering::SeqCst);
        let guard = Sending(inner);
        let stream = futures_util::stream::unfold(guard, move |guard| async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if guard.0.stops.load(Ordering::SeqCst) != stops {
                return None;
            }
            let mut packet = vec![0xFF_u8; 188 * 7];
            packet[0] = 0x47;
            Some((Ok(bytes::Bytes::from(packet)), guard))
        });
        Some(stream.boxed())
    }
}
