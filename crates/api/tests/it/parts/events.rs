use std::convert::Infallible;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use api::testing::auth::Unchecked;
use api::testing::events::{
    CHECK_EVERY, EDITS_TOLD_EVERY, HOME_CHANGED_EVERY, KEPT_FOR, Kept, Seen, SignIn, Since, audience, events_within,
    languages_changed, languages_changes, limits_changed, profile_changed, since, works_edited, works_settled,
};
use api::{Audience, Auth, Event, EventType, Hub, UNCHECKED_AT_MOST, Viewer};
use axum::http::HeaderMap;
use axum::response::sse::Event as SseEvent;
use context::{Context, ManualClock, SeededRandom};
use futures_util::{FutureExt, Stream, StreamExt};
use serde_json::{Map, Value};
use tokio::sync::watch;
use uuid::Uuid;

fn hub() -> (Arc<ManualClock>, Hub) {
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(1)));
    (clock, Hub::new(context))
}

fn stopping() -> (watch::Sender<bool>, watch::Receiver<bool>) {
    watch::channel(false)
}

/// The events for `viewer` after `after` (or from now), until the server
/// stops, with no limits.
fn events(
    hub: Hub,
    viewer: Viewer,
    after: Option<u64>,
    stopping: watch::Receiver<bool>,
    sign_in: Option<SignIn>,
) -> impl Stream<Item = Result<SseEvent, Infallible>> + Send + 'static {
    events_within(hub, viewer, None, after, stopping, sign_in)
}

fn viewer(admin: bool) -> Viewer {
    Viewer { account: Uuid::from_u128(1), profile: Uuid::from_u128(2), admin }
}

/// What limits of `access` let a viewer see, with no work wanted.
fn seen(access: &catalog::Access) -> Seen {
    Seen { access: access.clone(), works: [].into() }
}

fn event(audience: Audience) -> Event {
    Event::new(EventType::ServerStopping, audience, Map::new())
}

#[test]
fn a_librarys_changes_are_told_to_other_parts() {
    let (_clock, hub) = hub();
    let mut changes = hub.library_changes();
    let library = Uuid::from_u128(7);
    hub.publish(event(Audience::Library(library)));
    hub.publish(Event::library_changed(library));
    assert_eq!(changes.try_recv().ok(), Some(library));
    assert!(changes.try_recv().is_err(), "only library_changed");

    // Works matched by hand: one event for the pages, and each library for the others.
    let other = Uuid::from_u128(8);
    let before = hub.latest();
    works_settled(&hub, &[library, other]);
    assert_eq!(hub.latest(), before + 1, "one event, however many libraries");
    assert_eq!((changes.try_recv().ok(), changes.try_recv().ok()), (Some(library), Some(other)));
    works_settled(&hub, &[]);
    assert_eq!(hub.latest(), before + 2, "a work in no library is told of too");
    assert!(changes.try_recv().is_err());
}

fn seqs(events: Since) -> Option<Vec<u64>> {
    match events {
        Since::Events(events) => Some(events.iter().map(|e| e.seq).collect()),
        Since::TooMuch { .. } => None,
    }
}

#[test]
fn a_change_of_languages_is_told_to_what_words_as_it_goes() {
    let (_, hub) = hub();
    let mut languages = languages_changes(&hub);
    hub.publish(profile_changed(Uuid::from_u128(1)));
    hub.publish(limits_changed(Uuid::from_u128(1)));
    assert!(!languages.has_changed().unwrap(), "nothing of languages");
    hub.publish(languages_changed(Uuid::from_u128(1)));
    assert!(languages.has_changed().unwrap());
    languages.borrow_and_update();
    assert!(!languages.has_changed().unwrap());
}

#[test]
fn numbers_start_from_the_clock_and_rise_across_restarts() {
    let (clock, first) = hub();
    let a = first.publish(event(Audience::Everyone));
    assert_eq!(a, 1_795_000_000_000 * 1024);
    assert_eq!(first.publish(event(Audience::Everyone)), a + 1);
    clock.advance(Duration::from_millis(1));
    let restarted = Hub::new(Context::new(clock, Arc::new(SeededRandom::new(1))));
    assert!(restarted.publish(event(Audience::Everyone)) > a + 1);
    assert!(matches!(since(&restarted, a + 1), Since::TooMuch { .. }), "a number from before the restart");
}

#[test]
fn what_was_missed_comes_from_what_is_kept() {
    let (clock, hub) = hub();
    let before = hub.latest();
    let a = hub.publish(event(Audience::Everyone));
    let b = hub.publish(event(Audience::Everyone));
    assert_eq!(seqs(since(&hub, before)), Some(vec![a, b]));
    assert_eq!(seqs(since(&hub, a)), Some(vec![b]));
    assert_eq!(seqs(since(&hub, b)), Some(vec![]));
    assert_eq!(seqs(since(&hub, b + 1)), None, "a number the server hasn't reached");

    // An hour on, the next event pushes out those older than an hour.
    clock.advance(KEPT_FOR + Duration::from_millis(1));
    let c = hub.publish(event(Audience::Everyone));
    assert_eq!(seqs(since(&hub, b)), Some(vec![c]), "what's kept still follows on from b");
    assert_eq!(seqs(since(&hub, a)), None, "b is gone, so a's reader missed too much");
}

#[tokio::test(start_paused = true)]
async fn home_changed_is_sent_at_most_once_every_ten_seconds_for_each_library() {
    let (clock, hub) = hub();
    let library = Uuid::from_u128(7);
    let sent = |from: u64| match since(&hub, from) {
        Since::Events(events) => events
            .iter()
            .map(|e| {
                assert_eq!(e.kind, EventType::HomeChanged);
                e.audience.clone()
            })
            .collect::<Vec<_>>(),
        Since::TooMuch { .. } => panic!("all kept"),
    };
    let before = hub.latest();
    hub.home_changed(Some(library));
    hub.home_changed(None);
    assert_eq!(sent(before), [Audience::Library(library), Audience::Everyone], "the first of each at once");

    // Those within ten seconds, as one, once they've passed.
    let first = hub.latest();
    clock.advance(Duration::from_secs(4));
    hub.home_changed(Some(library));
    clock.advance(Duration::from_secs(1));
    hub.home_changed(Some(library));
    tokio::time::sleep(Duration::from_secs(6) - Duration::from_millis(1)).await;
    assert_eq!(sent(first), []);
    tokio::time::sleep(Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    assert_eq!(sent(first), [Audience::Library(library)]);
    let after = hub.latest();
    clock.advance(HOME_CHANGED_EVERY);
    tokio::time::sleep(HOME_CHANGED_EVERY * 2).await;
    assert_eq!(sent(after), [], "and nothing more after it");

    // Ten seconds after that one, the next is sent at once.
    let second = hub.latest();
    hub.home_changed(Some(library));
    assert_eq!(sent(second), [Audience::Library(library)]);
}

#[tokio::test(start_paused = true)]
async fn many_edits_are_told_at_most_once_every_ten_seconds() {
    let (clock, hub) = hub();
    let (a, b) = (Uuid::from_u128(7), Uuid::from_u128(8));
    let sent = |from: u64| match since(&hub, from) {
        Since::Events(events) => events.iter().map(|e| e.audience.clone()).collect::<Vec<_>>(),
        Since::TooMuch { .. } => panic!("all kept"),
    };
    let told = |libraries: &[Uuid], everyone| Audience::Libraries { libraries: libraries.into(), everyone };
    let mut others = hub.library_changes();
    let before = hub.latest();
    works_edited(&hub, &[a]);
    assert_eq!(sent(before), [told(&[a], false)], "the first at once");

    // A tool edits on: one more, naming every library, once ten seconds have passed.
    let first = hub.latest();
    for _ in 0..200 {
        works_edited(&hub, &[b]);
        works_edited(&hub, &[a]);
    }
    works_edited(&hub, &[]);
    tokio::time::sleep(EDITS_TOLD_EVERY - Duration::from_millis(1)).await;
    assert_eq!(sent(first), []);
    clock.advance(EDITS_TOLD_EVERY);
    tokio::time::sleep(Duration::from_millis(1)).await;
    tokio::task::yield_now().await;
    assert_eq!(sent(first), [told(&[a, b], true)]);
    let heard: Vec<_> = std::iter::from_fn(|| others.try_recv().ok()).collect();
    assert_eq!(heard, [a, a, b], "Jellyfin apps with them");

    // And the next after another ten seconds at once.
    let second = hub.latest();
    clock.advance(EDITS_TOLD_EVERY);
    tokio::time::sleep(EDITS_TOLD_EVERY * 2).await;
    assert_eq!(sent(second), [], "nothing more after it");
    works_edited(&hub, &[b]);
    assert_eq!(sent(second), [told(&[b], false)]);
}

#[test]
fn a_clock_put_back_keeps_events() {
    let (clock, hub) = hub();
    let a = hub.publish(event(Audience::Everyone));
    clock.set(SystemTime::UNIX_EPOCH);
    hub.publish(event(Audience::Everyone));
    assert_eq!(seqs(since(&hub, a - 1)).map(|s| s.len()), Some(2));
}

#[test]
fn audiences() {
    let (sam, alex) = (viewer(true), Viewer { profile: Uuid::from_u128(3), ..viewer(false) });
    assert!(Audience::Everyone.includes(&alex, None));
    assert!(Audience::Administrators.includes(&sam, None) && !Audience::Administrators.includes(&alex, None));
    assert!(
        Audience::Profile(sam.profile).includes(&sam, None) && !Audience::Profile(sam.profile).includes(&alex, None)
    );
    let kids = Uuid::from_u128(7);
    let only_kids = catalog::Access::new(Some(vec![kids]), Vec::new());
    let none = catalog::Access::nothing();
    assert!(Audience::Library(kids).includes(&alex, Some(&seen(&only_kids))));
    assert!(!Audience::Library(kids).includes(&alex, Some(&seen(&none))), "a library a profile doesn't see");
    assert!(Audience::Library(kids).includes(&sam, Some(&seen(&none))), "an administrator sees every library");
    // A want: who asked for it, of what they see, and administrators.
    let work = Uuid::from_u128(12);
    let wanted = |work| Audience::Wanted { profiles: [alex.profile].into(), library: kids, work };
    let with = |access: &catalog::Access| Seen { access: access.clone(), works: [work].into() };
    assert!(wanted(work).includes(&alex, None) && wanted(work).includes(&alex, Some(&with(&only_kids))));
    assert!(!wanted(work).includes(&alex, Some(&with(&none))), "its library isn't one it sees");
    assert!(!wanted(Uuid::from_u128(13)).includes(&alex, Some(&with(&only_kids))), "a work it doesn't see");
    assert!(!wanted(work).includes(&viewer(false), Some(&with(&only_kids))), "it didn't ask");
    assert!(wanted(Uuid::from_u128(13)).includes(&sam, None), "an administrator is told of every one");
    // Activity: a member's account's sessions to every administrator;
    // an administrator's account's to its own and the owner's alone.
    let member = Audience::Activity { account: Uuid::from_u128(9), guarded: None };
    assert!(member.includes(&sam, None) && !member.includes(&alex, None), "administrators only");
    let owner = Uuid::from_u128(8);
    let jordans = Audience::Activity { account: Uuid::from_u128(7), guarded: Some(owner) };
    assert!(!jordans.includes(&sam, None), "another administrator's account");
    assert!(jordans.includes(&Viewer { profile: owner, ..sam }, None), "the owner sees it");
    assert!(jordans.includes(&Viewer { account: Uuid::from_u128(7), ..sam }, None), "its own account");
}

#[test]
fn works_changed_in_several_libraries_names_only_those_seen() {
    let (sam, alex) = (viewer(true), Viewer { profile: Uuid::from_u128(3), ..viewer(false) });
    let (kids, films) = (Uuid::from_u128(7), Uuid::from_u128(8));
    let only_kids = catalog::Access::new(Some(vec![kids]), Vec::new());
    let none = catalog::Access::nothing();
    assert!(Event::works_changed(&[], false).is_none(), "nothing to tell");

    let both = Event::works_changed(&[kids, films], false).unwrap();
    assert!(audience(&both).includes(&alex, Some(&seen(&only_kids))), "one of them is seen");
    assert!(!audience(&both).includes(&alex, Some(&seen(&none))), "neither is");
    assert!(audience(&both).includes(&sam, Some(&seen(&none))), "an administrator sees every library");
    let kept = Kept::new(5, 0, &both);
    let libraries = |data: String| serde_json::from_str::<Value>(&data).unwrap()["libraries"].clone();
    assert_eq!(libraries(kept.data_for(&alex, Some(&only_kids))), serde_json::json!([kids.to_string()]));
    assert_eq!(
        libraries(kept.data_for(&sam, None)),
        serde_json::json!([kids.to_string(), films.to_string()]),
        "administrators are told of both"
    );
    assert_eq!(
        libraries(kept.data_for(&alex, None)),
        serde_json::json!([kids.to_string(), films.to_string()]),
        "no limits"
    );

    assert!(!kept.data.contains("\"library\""), "two libraries: no `library`");
    let one = Kept::new(7, 0, &Event::works_changed(&[kids], false).unwrap());
    assert!(one.data.contains(&format!("\"library\":\"{kids}\"")), "one library, as before: {}", one.data);

    // Of works in no library too: everyone's, naming what each sees.
    let elsewhere = Event::works_changed(&[films], true).unwrap();
    assert!(audience(&elsewhere).includes(&alex, Some(&seen(&none))));
    let kept = Kept::new(6, 0, &elsewhere);
    assert_eq!(libraries(kept.data_for(&alex, Some(&only_kids))), serde_json::json!([]));
    assert!(kept.data_for(&alex, Some(&only_kids)).contains("\"seq\":6"));
    assert!(!kept.data.contains("\"library\""), "not only its library's works changed");
}

async fn next(stream: &mut (impl Stream<Item = Result<SseEvent, Infallible>> + Unpin)) -> Option<String> {
    let event = tokio::time::timeout(Duration::from_secs(5), stream.next()).await.ok()??;
    let Ok(event) = event;
    Some(format!("{event:?}"))
}

#[tokio::test]
async fn a_stream_sends_what_its_viewer_may_see_then_ends_when_the_server_stops() {
    let (_clock, hub) = hub();
    let (stop, stopping) = stopping();
    let mut stream = Box::pin(events(hub.clone(), viewer(false), None, stopping, None));
    hub.publish(event(Audience::Administrators));
    let mine = hub.publish(event(Audience::Profile(viewer(false).profile)));
    let sent = next(&mut stream).await.unwrap_or_default();
    assert!(sent.contains(&mine.to_string()), "{sent}");

    let last = hub.publish(event(Audience::Everyone));
    stop.send_replace(true);
    let sent = next(&mut stream).await.unwrap_or_default();
    assert!(sent.contains(&last.to_string()), "what was published before the stop still goes: {sent}");
    assert!(next(&mut stream).await.is_none(), "then the stream ends");
}

/// A sign-in that holds until it's ended.
struct Ending(Arc<Mutex<Option<Viewer>>>);

impl Auth for Ending {
    fn viewer<'a>(
        &'a self,
        _: &'a HeaderMap,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(*self.0.lock().unwrap_or_else(PoisonError::into_inner)))
    }
}

fn sign_in(auth: Arc<dyn Auth>, clock: Arc<ManualClock>) -> SignIn {
    let context = Context::new(clock, Arc::new(SeededRandom::new(2)));
    let ended = watch::channel(()).1;
    SignIn { auth, headers: HeaderMap::new(), context, unchecked: Unchecked::default(), ended }
}

/// A sign-in that can't be checked.
struct Unsure;

impl Auth for Unsure {
    fn viewer<'a>(
        &'a self,
        _: &'a HeaderMap,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<Viewer>> + Send + 'a>> {
        Box::pin(std::future::ready(None))
    }

    fn check<'a>(
        &'a self,
        _: &'a HeaderMap,
        _: bool,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<Viewer>, ()>> + Send + 'a>> {
        Box::pin(std::future::ready(Err(())))
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_whose_sign_in_cant_be_checked_for_long_ends() {
    let (clock, hub) = hub();
    let (_stop, stopping) = stopping();
    let sign_in = sign_in(Arc::new(Unsure), clock.clone());
    let mut stream = Box::pin(events(hub.clone(), viewer(true), None, stopping, Some(sign_in)));
    let first = hub.publish(event(Audience::Administrators));
    assert!(next(&mut stream).await.unwrap_or_default().contains(&first.to_string()), "a hitch keeps it");

    clock.advance(UNCHECKED_AT_MOST);
    tokio::time::advance(CHECK_EVERY).await;
    hub.publish(event(Audience::Everyone));
    assert!(next(&mut stream).await.is_none(), "unchecked that long, it ends");
}

#[tokio::test(start_paused = true)]
async fn a_stream_ends_once_its_sign_in_no_longer_holds() {
    let (clock, hub) = hub();
    let (_stop, stopping) = stopping();
    let now = Arc::new(Mutex::new(Some(viewer(true))));
    let sign_in = sign_in(Arc::new(Ending(now.clone())), clock);
    let mut stream = Box::pin(events(hub.clone(), viewer(true), None, stopping, Some(sign_in)));
    let first = hub.publish(event(Audience::Administrators));
    assert!(next(&mut stream).await.unwrap_or_default().contains(&first.to_string()));

    // Still an administrator's after a check: it carries on.
    tokio::time::advance(CHECK_EVERY + Duration::from_secs(1)).await;
    let second = hub.publish(event(Audience::Administrators));
    assert!(next(&mut stream).await.unwrap_or_default().contains(&second.to_string()));

    // Made a member: the next check ends it, even with events waiting.
    *now.lock().unwrap_or_else(PoisonError::into_inner) = Some(viewer(false));
    tokio::time::advance(CHECK_EVERY).await;
    hub.publish(event(Audience::Everyone));
    assert!(next(&mut stream).await.is_none(), "it ends within a check");
}

#[tokio::test(start_paused = true)]
async fn a_stream_ends_as_its_sign_in_does() {
    let (clock, hub) = hub();
    let (_stop, stopping) = stopping();
    let now = Arc::new(Mutex::new(Some(viewer(true))));
    let (tell, ended) = watch::channel(());
    let sign_in = SignIn { ended, ..sign_in(Arc::new(Ending(now.clone())), clock) };
    let mut stream = Box::pin(events(hub.clone(), viewer(true), None, stopping, Some(sign_in)));
    let first = hub.publish(event(Audience::Everyone));
    assert!(next(&mut stream).await.unwrap_or_default().contains(&first.to_string()));

    // Another's sign-in ended: it carries on, waiting and told of more.
    tell.send_replace(());
    assert!(next(&mut stream).now_or_never().is_none());
    let second = hub.publish(event(Audience::Everyone));
    assert!(next(&mut stream).await.unwrap_or_default().contains(&second.to_string()));

    // Its own: at once, with no check due.
    *now.lock().unwrap_or_else(PoisonError::into_inner) = None;
    tell.send_replace(());
    assert_eq!(next(&mut stream).now_or_never(), Some(None), "it ends at once");
}

#[tokio::test]
async fn a_stream_that_starts_after_the_stop_is_still_told() {
    let (_clock, hub) = hub();
    let (stop, stopping) = stopping();
    hub.publish(event(Audience::Everyone));
    stop.send_replace(true);
    let mut late = Box::pin(events(hub.clone(), viewer(false), None, stopping, None));
    let sent = next(&mut late).await.unwrap_or_default();
    assert!(sent.contains("server_stopping"), "{sent}");
    assert!(next(&mut late).await.is_none());
}

fn scan(location: u128, running: bool) -> Event {
    Event::scan(&scan::ScanChange {
        library: Uuid::from_u128(7),
        location: Uuid::from_u128(location),
        running,
        nfos_told: false,
        titles: Vec::new(),
    })
}

#[tokio::test]
async fn a_scan_is_told_by_its_number_and_its_location_only_to_administrators() {
    let (_clock, hub) = hub();
    let (_stop, stopping) = stopping();
    let mut member = Box::pin(events(hub.clone(), viewer(false), None, stopping.clone(), None));
    let mut admin = Box::pin(events(hub.clone(), viewer(true), None, stopping, None));
    let location = Uuid::from_u128(1).to_string();
    let started = hub.publish(scan(1, true));
    hub.publish(scan(1, false));
    for (stream, sees) in [(&mut member, false), (&mut admin, true)] {
        for kind in ["scan_started", "scan_finished"] {
            let sent = next(stream).await.unwrap_or_default();
            assert!(sent.contains(&format!("event: {kind}")), "{sent}");
            assert!(sent.contains(&format!("\\\"scan\\\":{started}")), "both carry the start's number: {sent}");
            assert!(sent.contains(&Uuid::from_u128(7).to_string()), "and the library: {sent}");
            assert_eq!(sent.contains(&location), sees, "the location goes to administrators alone: {sent}");
        }
    }
}

#[tokio::test]
async fn a_stream_that_starts_afresh_begins_with_the_scans_running() {
    let (_clock, hub) = hub();
    hub.publish(scan(1, true));
    let second = hub.publish(scan(2, true));
    hub.publish(scan(1, false));
    let latest = hub.latest();
    let (_stop, stopping) = stopping();
    let mut fresh = Box::pin(events(hub.clone(), viewer(true), None, stopping.clone(), None));
    let sent = next(&mut fresh).await.unwrap_or_default();
    assert!(sent.contains("event: scan_started") && sent.contains(&format!("id: {latest}")), "{sent}");
    assert!(
        sent.contains(&Uuid::from_u128(2).to_string()) && sent.contains(&format!("\\\"seq\\\":{latest}")),
        "{sent}"
    );
    assert!(sent.contains(&format!("\\\"scan\\\":{second}")), "numbered as its own start: {sent}");
    // A member's begins with it too, without its location.
    let mut member = Box::pin(events(hub.clone(), viewer(false), None, stopping.clone(), None));
    let sent = next(&mut member).await.unwrap_or_default();
    assert!(sent.contains("event: scan_started") && sent.contains(&format!("\\\"scan\\\":{second}")), "{sent}");
    assert!(!sent.contains(&Uuid::from_u128(2).to_string()), "{sent}");
    // Then what comes next, and nothing about the scan that ended.
    let after = hub.publish(scan(2, false));
    let sent = next(&mut fresh).await.unwrap_or_default();
    assert!(sent.contains("event: scan_finished") && sent.contains(&format!("id: {after}")), "{sent}");

    // A client that reconnects in time gets what it missed instead.
    hub.publish(scan(3, true));
    let mut back = Box::pin(events(hub.clone(), viewer(true), Some(after), stopping.clone(), None));
    let sent = next(&mut back).await.unwrap_or_default();
    assert!(sent.contains(&Uuid::from_u128(3).to_string()), "{sent}");
    assert!(tokio::time::timeout(Duration::from_millis(50), back.next()).await.is_err(), "nothing more");

    // One that missed too much gets `reset`, then the scans running.
    let mut reset = Box::pin(events(hub.clone(), viewer(true), Some(1), stopping.clone(), None));
    assert!(next(&mut reset).await.unwrap_or_default().contains("event: reset"));
    let sent = next(&mut reset).await.unwrap_or_default();
    assert!(sent.contains("event: scan_started") && sent.contains(&Uuid::from_u128(3).to_string()), "{sent}");
    let mut member = Box::pin(events(hub.clone(), viewer(false), Some(1), stopping, None));
    assert!(next(&mut member).await.unwrap_or_default().contains("event: reset"));
    let sent = next(&mut member).await.unwrap_or_default();
    assert!(sent.contains("event: scan_started") && !sent.contains(&Uuid::from_u128(3).to_string()), "{sent}");
}

#[tokio::test]
async fn a_reconnecting_client_gets_what_it_missed_or_reset() {
    let (_clock, hub) = hub();
    let a = hub.publish(event(Audience::Everyone));
    let b = hub.publish(event(Audience::Everyone));

    let (_stop, stopping) = stopping();
    let mut caught_up = Box::pin(events(hub.clone(), viewer(false), Some(a), stopping.clone(), None));
    let sent = next(&mut caught_up).await.unwrap_or_default();
    assert!(sent.contains(&format!("id: {b}")), "{sent}");

    let mut from_elsewhere = Box::pin(events(hub.clone(), viewer(false), Some(1), stopping, None));
    let sent = next(&mut from_elsewhere).await.unwrap_or_default();
    assert!(sent.contains("event: reset") && sent.contains(&format!("id: {b}")), "{sent}");
}
