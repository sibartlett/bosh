//! A Plex account that doesn't own the server a move is from
//! (moving-in.md#progress-and-the-report): what the move says of it, and who
//! can go on with it.

#![allow(clippy::unwrap_used)]

use std::time::Duration;

use moving_in::fake::FakePlex;
use moving_in::{Becomes, MoveError, MoveStateName, MovingIn, PersonRequest, StartRequest};
use uuid::Uuid;

use crate::plex::{Server, plex, server, without_sam};

/// How often plex.tv was asked for an account's servers.
fn asked(fake: &FakePlex) -> usize {
    fake.requests().iter().filter(|r| r.contains("/api/v2/resources")).count()
}

/// A server with a move waiting for a sign-in, as after a restart, its Plex
/// server not answering.
async fn waiting_for_a_sign_in(fake: &FakePlex) -> Server {
    plex(fake);
    let s = server(fake).await;
    s.signed_in(fake).await;
    let _ = s.plan().await;
    fake.set_down(true);
    s.moving_in.start(s.account, s.profile, without_sam()).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;
    let mut changes = s.moving_in.changes();
    s.moving_in.forget();
    let state = s.until(MoveStateName::NeedsSignIn).await;
    assert!(!state.signed_in && !state.wrong_account, "nobody is signed in");
    // Told of a moment after it's saved: a test that listens next hears
    // only what comes after.
    let told = async { while changes.recv().await.unwrap().state != MoveStateName::NeedsSignIn {} };
    tokio::time::timeout(Duration::from_secs(20), told).await.unwrap();
    s.clock.advance(Duration::from_secs(1));
    s
}

/// A waiting move given an account that doesn't own its server says so at
/// once, on every tab, and as long as nobody else signs in, whether Plex
/// answers or not; the owner's sign-in goes on with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_move_says_the_account_doesnt_own_its_server() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    let [tab, other] = [1, 2].map(|n| s.moving_in.for_tab(s.account, Uuid::from_u128(n)));
    let wrong = async || {
        for seen in [&tab, &other, &s.moving_in] {
            let state = seen.state().await.unwrap();
            assert_eq!((state.state, state.wrong_account), (MoveStateName::NeedsSignIn, true), "{state:?}");
        }
    };
    // Robin's is shared with them, not their own.
    tab.start_sign_in().await.unwrap();
    fake.allow_as("2");
    let mut changes = s.moving_in.changes();
    assert!(tab.sign_in_state().await.unwrap().signed_in);
    wrong().await;
    // Tabs that ask only as it changes hear of it, though it waits as before.
    assert_eq!(changes.try_recv().map(|change| change.state), Ok(MoveStateName::NeedsSignIn));
    let home = s.moving_in.home_line(s.profile, true).await.unwrap().unwrap();
    assert_eq!((home.waiting.as_deref(), home.wrong_account), (Some("sign_in"), true));
    // Asked again, as when the first answer was lost.
    assert!(tab.sign_in_state().await.unwrap().signed_in);

    // Its job has looked: with the Plex server away, with plex.tv away too,
    // and with both back.
    let looked = async || {
        for _ in 0..3 {
            let before = asked(&fake);
            for _ in 0..400 {
                if asked(&fake) > before {
                    break;
                }
                s.clock.advance(Duration::from_secs(61));
                s.jobs.wake();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(asked(&fake) > before, "the move looks again");
            wrong().await;
        }
    };
    looked().await;
    fake.set_lists_down(true);
    looked().await;
    fake.set_lists_down(false);
    fake.set_down(false);
    looked().await;

    // Another account that doesn't either, by its token.
    assert!(other.sign_in_with_token(s.account, "tv-3", None).await.unwrap().signed_in);
    wrong().await;

    s.clock.advance(Duration::from_secs(1));
    other.start_sign_in().await.unwrap();
    wrong().await;
    fake.allow();
    assert!(other.sign_in_state().await.unwrap().signed_in);
    assert!(!tab.state().await.unwrap().wrong_account);
    assert!(!s.until(MoveStateName::Finished).await.wrong_account);
}

/// plex.tv not saying which servers an account has as it signs in, the
/// move finds out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_finds_out_itself_that_the_account_doesnt_own_its_server() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    let tab = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    fake.set_lists_down(true);
    tab.start_sign_in().await.unwrap();
    fake.allow_as("2");
    assert!(tab.sign_in_state().await.unwrap().signed_in);
    assert!(!tab.state().await.unwrap().wrong_account, "not known yet");
    s.until(MoveStateName::WaitingForPlex).await;
    fake.set_lists_down(false);
    assert!(s.until(MoveStateName::NeedsSignIn).await.wrong_account);
}

/// The owner's window, opened before another account was given to the move,
/// still goes on with it, before its job has looked at the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_window_of_the_owners_replaces_an_account_that_doesnt_own_the_server() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    let [owners, others] = [1, 2].map(|n| s.moving_in.for_tab(s.account, Uuid::from_u128(n)));
    owners.start_sign_in().await.unwrap();
    others.start_sign_in().await.unwrap();
    fake.allow_as("2");
    assert!(others.sign_in_state().await.unwrap().signed_in);
    assert!(others.state().await.unwrap().wrong_account);
    s.clock.advance(Duration::from_secs(1));
    fake.allow();
    assert!(owners.sign_in_state().await.unwrap().signed_in);
    assert!(!others.state().await.unwrap().wrong_account, "the move has the owner's");
}

/// Moving in again isn't started signed in to an account that doesn't own
/// the last move's server, stopped or finished.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_in_again_needs_the_account_that_owns_the_server() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.moving_in.stop().await.unwrap();
    s.until(MoveStateName::Stopped).await;
    fake.set_down(false);
    let again = || StartRequest { again: true, ..StartRequest::default() };
    let refused = async |tab: u128, at: MoveStateName| {
        s.clock.advance(Duration::from_secs(1));
        let tab = s.moving_in.for_tab(s.account, Uuid::from_u128(tab));
        // plex.tv says so as they sign in, or as it's started.
        for unsaid in [false, true] {
            fake.set_lists_down(unsaid);
            tab.sign_in_with_token(s.account, "tv-2", None).await.unwrap();
            fake.set_lists_down(false);
            assert_eq!(tab.state().await.unwrap().wrong_account, !unsaid);
            assert_eq!(tab.start(s.account, s.profile, again()).await, Err(MoveError::NotOwned));
            let state = tab.state().await.unwrap();
            assert_eq!((state.state, state.signed_in, state.wrong_account), (at, true, true));
        }
        // Known already, plex.tv not answering now changes nothing.
        fake.set_lists_down(true);
        assert_eq!(tab.start(s.account, s.profile, again()).await, Err(MoveError::NotOwned));
        fake.set_lists_down(false);
        assert!(!s.moving_in.state().await.unwrap().wrong_account, "theirs is that tab's alone");
    };
    refused(1, MoveStateName::Stopped).await;
    s.signed_in(&fake).await;
    s.moving_in.start(s.account, s.profile, again()).await.unwrap();
    s.until(MoveStateName::Finished).await;
    refused(2, MoveStateName::Finished).await;
}

/// plex.tv slow to list an account's servers doesn't hold up its sign-in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_doesnt_wait_long_for_the_accounts_servers() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    fake.hold_path(Some("api/v2/resources"));
    let tab = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    let signing_in = tab.sign_in_with_token(s.account, "tv-2", None);
    let state = tokio::time::timeout(Duration::from_secs(20), signing_in).await.expect("it goes on").unwrap();
    assert!(state.signed_in);
    assert!(!tab.state().await.unwrap().wrong_account, "not known yet");
    fake.hold_path(None);
}

/// The Plex server given another token of its own while the move waits for
/// it: the move goes on with that one, without another sign-in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_move_signed_in_for_again_takes_the_servers_new_token() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.moving_in.sign_in_with_token(s.account, FakePlex::OWNER_TOKEN, None).await.unwrap();
    s.until(MoveStateName::WaitingForPlex).await;
    fake.change_server_tokens();
    fake.set_down(false);
    s.until(MoveStateName::Finished).await;
}

/// A server that became the account's since it was listed is found as it's
/// chosen; one still not theirs is refused, plex.tv answering or not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_not_among_those_known_is_looked_for_anew() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.moving_in.stop().await.unwrap();
    s.until(MoveStateName::Stopped).await;
    fake.set_down(false);
    let tab = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    tab.sign_in_with_token(s.account, "tv-2", None).await.unwrap();
    let machine = tab.state().await.unwrap().run.unwrap().server_id;
    let choose = async || tab.choose_server(s.account, Some(&machine), None).await.map(|server| server.id);
    assert_eq!(choose().await, Err(MoveError::NotOwned));
    fake.set_lists_down(true);
    assert_eq!(choose().await, Err(MoveError::NotOwned));
    fake.set_lists_down(false);
    fake.give_server_to("2");
    assert_eq!(choose().await, Ok(machine.clone()));
    assert!(!tab.state().await.unwrap().wrong_account);
}

/// A move given an account that doesn't own its server before its people
/// are made (after a restart, say) makes nobody without their picture: it
/// waits for the owner's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn people_arent_made_with_an_account_that_doesnt_own_the_server() {
    let fake = FakePlex::start().await;
    plex(&fake);
    let s = server(&fake).await;
    s.signed_in(&fake).await;
    let _ = s.plan().await;
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    let people = vec![PersonRequest { plex_user: "2".into(), becomes: Becomes::Profile, profile: None, pin: None }];
    s.moving_in.start(s.account, s.profile, StartRequest { people, ..without_sam() }).await.unwrap();
    s.moving_in.forget();
    s.moving_in.sign_in_with_token(s.account, "tv-2", None).await.unwrap();
    s.jobs.resume(moving_in::MOVE).await.unwrap();
    let state = s.until(MoveStateName::NeedsSignIn).await;
    assert!(state.wrong_account);
    assert!(state.run.unwrap().progress.people.is_empty(), "nobody is made yet");
}

/// What every tab, the bell among them, and Home say of the move: its
/// state, whether another account is asked for, and Home's `waiting`.
async fn said(s: &Server, tabs: &[&MovingIn]) -> (MoveStateName, bool, Option<String>) {
    let home = s.moving_in.home_line(s.profile, true).await.unwrap().unwrap();
    let said = tabs[0].state().await.unwrap();
    for tab in tabs {
        let now = tab.state().await.unwrap();
        assert_eq!((now.state, now.wrong_account, now.signed_in), (said.state, said.wrong_account, said.signed_in));
        assert_eq!(now.run.unwrap().progress.waiting, home.waiting);
    }
    assert_eq!(home.wrong_account, said.wrong_account);
    (said.state, said.wrong_account, home.waiting)
}

/// It asks for a sign-in: nobody's signed in, or an account that doesn't own its server is.
fn asks(wrong_account: bool) -> (MoveStateName, bool, Option<String>) {
    (MoveStateName::NeedsSignIn, wrong_account, Some("sign_in".into()))
}

const GOES_ON: (MoveStateName, bool, Option<String>) = (MoveStateName::Running, false, None);

/// The owner's sign-in ends the asking at once, on every tab and on Home,
/// before the step the move is on has done anything; forgotten (a restart),
/// it's asked for again, though the step never ended.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_owners_sign_in_ends_the_asking_at_once() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    let [tab, other] = [1, 2].map(|n| s.moving_in.for_tab(s.account, Uuid::from_u128(n)));
    let tabs = [&tab, &other, &s.moving_in];
    let mut changes = s.moving_in.changes();
    tab.start_sign_in().await.unwrap();
    assert_eq!(said(&s, &tabs).await, asks(false), "not allowed yet");
    fake.allow();
    let signed_in = tab.sign_in_state().await.unwrap();
    assert!(signed_in.signed_in && !signed_in.wrong_account);
    assert_eq!(said(&s, &tabs).await, GOES_ON);
    assert_eq!(changes.try_recv().map(|change| change.state), Ok(MoveStateName::Running), "other tabs hear of it");
    s.moving_in.forget();
    assert_eq!(said(&s, &tabs).await, asks(false), "a restart forgets the sign-in");
}

/// Signed in while the step it's on goes on a long time, the move doesn't
/// ask again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_long_step_signed_in_for_doesnt_ask() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    fake.set_down(false);
    fake.hold_path(Some("library/sections/1/all"));
    let tab = s.moving_in.for_tab(s.account, Uuid::from_u128(1));
    tab.sign_in_with_token(s.account, FakePlex::OWNER_TOKEN, None).await.unwrap();
    s.asked_held(&fake).await;
    assert_eq!(said(&s, &[&tab, &s.moving_in]).await, GOES_ON);
    fake.hold_path(None);
    s.until(MoveStateName::Finished).await;
}

/// Another account's sign-in doesn't take the place of the owner's, begun
/// before it or after, and says whose the server isn't; the owner signing in
/// again does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_accounts_sign_in_leaves_the_owners() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    let [owners, others, early, again] = [1, 2, 3, 4].map(|n| s.moving_in.for_tab(s.account, Uuid::from_u128(n)));
    let tabs = [&owners, &others, &early, &again, &s.moving_in];
    early.start_sign_in().await.unwrap();
    owners.sign_in_with_token(s.account, FakePlex::OWNER_TOKEN, None).await.unwrap();
    assert_eq!(said(&s, &tabs).await, GOES_ON);
    s.clock.advance(Duration::from_secs(1));

    // With its window, opened since and before, and asked again, as when
    // the answer was lost.
    others.start_sign_in().await.unwrap();
    fake.allow_as("2");
    for tab in [&others, &others, &early, &early] {
        let state = tab.sign_in_state().await.unwrap();
        assert!(state.signed_in && state.wrong_account, "{state:?}");
        assert_eq!(said(&s, &tabs).await, GOES_ON);
        assert!(owners.sign_in_state().await.unwrap().signed_in, "the move has the owner's");
    }
    s.clock.advance(Duration::from_secs(1));
    // With a token.
    assert!(others.sign_in_with_token(s.account, "tv-3", None).await.unwrap().wrong_account);
    assert_eq!(said(&s, &tabs).await, GOES_ON);
    // plex.tv not saying whose the server is, the one that works stays.
    fake.set_lists_down(true);
    assert!(!others.sign_in_with_token(s.account, "tv-2", None).await.unwrap().wrong_account, "not known");
    fake.set_lists_down(false);
    assert!(owners.sign_in_state().await.unwrap().signed_in);

    s.clock.advance(Duration::from_secs(1));
    let state = again.sign_in_with_token(s.account, FakePlex::OWNER_TOKEN, None).await.unwrap();
    assert!(state.signed_in && !state.wrong_account);
    assert!(!owners.sign_in_state().await.unwrap().signed_in, "the move has the newer one");
    assert!(again.sign_in_state().await.unwrap().signed_in);
    assert_eq!(said(&s, &tabs).await, GOES_ON);

    fake.set_down(false);
    s.jobs.resume(moving_in::MOVE).await.unwrap();
    s.until(MoveStateName::Finished).await;
}

/// A sign-in Plex refuses is asked for again, every tab hearing of it, and
/// then keeps no other account's from being taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_plex_refuses_is_asked_for_again() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    let [owners, others] = [1, 2].map(|n| s.moving_in.for_tab(s.account, Uuid::from_u128(n)));
    let tabs = [&owners, &others, &s.moving_in];
    owners.sign_in_with_token(s.account, FakePlex::OWNER_TOKEN, None).await.unwrap();
    assert_eq!(said(&s, &tabs).await, GOES_ON);
    let mut changes = s.moving_in.changes();
    fake.set_down(false);
    fake.set_tokens_refused(true);
    s.jobs.resume(moving_in::MOVE).await.unwrap();
    s.until(MoveStateName::NeedsSignIn).await;
    assert_eq!(said(&s, &tabs).await, asks(false));
    let told = tokio::time::timeout(Duration::from_secs(20), changes.recv()).await.expect("other tabs hear of it");
    assert_eq!(told.map(|change| change.state), Ok(MoveStateName::NeedsSignIn));
    fake.set_tokens_refused(false);
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    s.clock.advance(Duration::from_secs(1));
    assert!(others.sign_in_with_token(s.account, "tv-2", None).await.unwrap().wrong_account);
    assert_eq!(said(&s, &tabs).await, asks(true));
}

/// A sign-in Plex refused gives way to a new one though the server has gone
/// away since, and plex.tv doesn't say whose the new one is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_sign_in_gives_way_though_the_server_went_away() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    let [first, again] = [1, 2].map(|n| s.moving_in.for_tab(s.account, Uuid::from_u128(n)));
    fake.set_down(false);
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    first.sign_in_with_token(s.account, FakePlex::OWNER_TOKEN, None).await.unwrap();
    fake.set_tokens_refused(true);
    s.jobs.resume(moving_in::MOVE).await.unwrap();
    s.until(MoveStateName::NeedsSignIn).await;
    s.clock.advance(Duration::from_secs(1));
    again.start_sign_in().await.unwrap();
    fake.set_tokens_refused(false);
    fake.set_down(true);
    s.until(MoveStateName::WaitingForPlex).await;
    fake.set_lists_down(true);
    fake.allow();
    assert!(again.sign_in_state().await.unwrap().signed_in);
    assert!(!first.sign_in_state().await.unwrap().signed_in, "the move has the new one");
}

/// plex.tv not saying whose either is, a newer sign-in is taken: the one
/// before may not be the owner's. One known to be the owner's is taken
/// though its window opened before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_nobody_knows_the_owner_of_gives_way() {
    let fake = FakePlex::start().await;
    let s = waiting_for_a_sign_in(&fake).await;
    s.jobs.pause(moving_in::MOVE, None).await.unwrap();
    fake.set_lists_down(true);
    let [others, owners, early] = [1, 2, 3].map(|n| s.moving_in.for_tab(s.account, Uuid::from_u128(n)));
    early.start_sign_in().await.unwrap();
    others.sign_in_with_token(s.account, "tv-2", None).await.unwrap();
    s.clock.advance(Duration::from_secs(1));
    owners.sign_in_with_token(s.account, FakePlex::OWNER_TOKEN, None).await.unwrap();
    assert!(!others.sign_in_state().await.unwrap().signed_in, "the move has the newer one");
    fake.set_lists_down(false);
    fake.allow();
    assert!(early.sign_in_state().await.unwrap().signed_in);
    assert!(!owners.sign_in_state().await.unwrap().signed_in, "the move has the one known to be the owner's");
    fake.set_down(false);
    s.jobs.resume(moving_in::MOVE).await.unwrap();
    assert!(!s.until(MoveStateName::Finished).await.wrong_account);
}
