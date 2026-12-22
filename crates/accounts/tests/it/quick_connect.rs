//! Quick Connect's rules (jellyfin.md#quick-connect): a code lasts 10
//! minutes and is used once, its secret signs in only the device that
//! asked, wrong codes lock approving, a PIN is asked as switching would
//! ask it, and turned off it does nothing.

#![allow(clippy::unwrap_used)]

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use accounts::quick_connect::{QUICK_CONNECT_LASTS, STARTS_FROM_AN_ADDRESS, UNDO_WITHIN, WRONG_CODES};
use accounts::{Accounts, AccountsError, AppDevice, Device, Role, SessionViewer};
use context::{Context, ManualClock, SeededRandom};

const PASSWORD: &str = "correct horse battery";

struct Setup {
    _dir: tempfile::TempDir,
    db: db::Db,
    clock: Arc<ManualClock>,
    accounts: Accounts,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::Db::open(&dir.path().join("bosh.db")).await.unwrap();
    db.migrate().await.unwrap();
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(7)));
    let accounts = Accounts::new(context, db.clone());
    Setup { _dir: dir, db, clock, accounts }
}

fn address() -> Option<IpAddr> {
    Some("192.168.1.40".parse().unwrap())
}

fn app() -> AppDevice {
    AppDevice { app: "Swiftfin".into(), device: "Living room".into(), device_id: "atv-1".into(), version: "1.3".into() }
}

/// Looks `code` up as `viewer` and approves it as `profile`, as the web
/// client does.
async fn approve(
    s: &Setup,
    viewer: &SessionViewer,
    code: &str,
    profile: uuid::Uuid,
    pin: Option<&str>,
) -> Result<accounts::Me, AccountsError> {
    let request = s.accounts.look_up_quick_connect(viewer, code).await?.id;
    s.accounts.approve_quick_connect(viewer, request, code, profile, pin).await
}

async fn owner(s: &Setup) -> SessionViewer {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let device = Device { user_agent: "Firefox".into(), address: address(), path_home: None, address_outside: true };
    let signed_in = s.accounts.setup(&code, "Sam", PASSWORD, None, &device).await.unwrap();
    s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap()
}

#[tokio::test]
async fn an_approved_code_signs_its_device_in_once() {
    let s = setup().await;
    let sam = owner(&s).await;
    let started = s.accounts.start_quick_connect(&app(), address(), Some(false)).await.unwrap();
    assert_eq!(started.code.len(), 6);
    let secret = started.secret.expose().to_owned();
    let state = s.accounts.quick_connect_state(&secret).await.unwrap().unwrap();
    assert!(!state.approved);
    assert_eq!(state.app, app());

    let waiting = s.accounts.look_up_quick_connect(&sam, &started.code).await.unwrap();
    assert_eq!((waiting.app.as_str(), waiting.device.as_str()), ("Swiftfin", "Living room"));
    assert_eq!(waiting.path_home, Some(false));
    assert_eq!(waiting.address, "192.168.1.40");
    let early = s.accounts.quick_connect_sign_in(&secret, "atv-1").await;
    assert!(matches!(early, Err(AccountsError::NotFound)), "not approved yet: {early:?}");

    let spaced = format!("{} {}", &started.code[..3], &started.code[3..]);
    let me = s.accounts.approve_quick_connect(&sam, waiting.id, &spaced, sam.profile, None).await.unwrap();
    assert_eq!(me.profile, sam.profile);
    assert!(s.accounts.quick_connect_state(&secret).await.unwrap().unwrap().approved);
    let again = s.accounts.approve_quick_connect(&sam, waiting.id, &started.code, sam.profile, None).await;
    assert!(matches!(again, Err(AccountsError::CodeNotWaiting)), "approved once: {again:?}");

    let elsewhere = s.accounts.quick_connect_sign_in(&secret, "phone-2").await;
    assert!(matches!(elsewhere, Err(AccountsError::NotFound)), "only the device that asked: {elsewhere:?}");
    let signed_in = s.accounts.quick_connect_sign_in(&secret.to_ascii_lowercase(), "atv-1").await.unwrap();
    assert_eq!(signed_in.me.profile, sam.profile);
    let token = s.accounts.jellyfin_token(signed_in.token.expose()).await.unwrap().unwrap();
    assert_eq!((token.profile, token.device_id.as_str()), (sam.profile, "atv-1"));
    let (made_by, approved_by, path_home): (String, Option<uuid::Uuid>, Option<bool>) =
        sqlx::query_as("SELECT made_by, approved_by, path_home FROM jellyfin_tokens WHERE id = ?1")
            .bind(signed_in.id)
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(path_home, Some(false));
    assert_eq!((made_by.as_str(), approved_by), ("quick_connect", Some(sam.profile)));

    let used = s.accounts.quick_connect_sign_in(&secret, "atv-1").await;
    assert!(matches!(used, Err(AccountsError::NotFound)), "used once: {used:?}");
    assert_eq!(s.accounts.quick_connect_state(&secret).await.unwrap(), None);
}

#[tokio::test]
async fn a_code_lasts_ten_minutes() {
    let s = setup().await;
    let sam = owner(&s).await;
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    s.clock.advance(QUICK_CONNECT_LASTS);
    let late = s.accounts.look_up_quick_connect(&sam, &started.code).await;
    assert!(matches!(late, Err(AccountsError::CodeNotWaiting)), "{late:?}");
    assert_eq!(s.accounts.quick_connect_state(started.secret.expose()).await.unwrap(), None);

    // Approved near the end, it waits a minute more for the app's look.
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    s.clock.advance(QUICK_CONNECT_LASTS - Duration::from_secs(5));
    approve(&s, &sam, &started.code, sam.profile, None).await.unwrap();
    s.clock.advance(Duration::from_secs(30));
    s.accounts.quick_connect_sign_in(started.secret.expose(), "atv-1").await.unwrap();
}

#[tokio::test]
async fn ten_wrong_codes_in_a_minute_lock_approving() {
    let s = setup().await;
    let sam = owner(&s).await;
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let wrong = if started.code == "000000" { "000001" } else { "000000" };
    for n in 0..WRONG_CODES {
        let answer = s.accounts.look_up_quick_connect(&sam, if n % 2 == 0 { wrong } else { "nope" }).await;
        assert!(matches!(answer, Err(AccountsError::CodeNotWaiting)), "{n}: {answer:?}");
    }
    let locked = s.accounts.look_up_quick_connect(&sam, &started.code).await;
    let Err(AccountsError::QuickConnectLocked { retry_after }) = locked else { panic!("{locked:?}") };
    assert_eq!(retry_after, Duration::from_secs(600));
    let approving = s.accounts.approve_quick_connect(&sam, uuid::Uuid::nil(), &started.code, sam.profile, None).await;
    assert!(matches!(approving, Err(AccountsError::QuickConnectLocked { .. })), "{approving:?}");

    // After 10 minutes, it's lifted.
    s.clock.advance(Duration::from_secs(300));
    let still = s.accounts.look_up_quick_connect(&sam, &started.code).await;
    assert!(matches!(still, Err(AccountsError::QuickConnectLocked { .. })), "{still:?}");
    s.clock.advance(Duration::from_secs(300));
    let fresh = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    s.accounts.look_up_quick_connect(&sam, &fresh.code).await.unwrap();
}

#[tokio::test]
async fn a_pin_is_asked_as_switching_asks_it() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = s.accounts.add_profile(&sam, sam.account, "Kid").await.unwrap();
    s.accounts.set_pin(&sam, sam.profile, "1234").await.unwrap();
    s.accounts.set_pin(&sam, kid.id, "9876").await.unwrap();

    // From the main profile, never.
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let me = approve(&s, &sam, &started.code, kid.id, None).await.unwrap();
    assert_eq!(me.profile_name, "Kid");

    // From another profile, the main profile's PIN.
    s.accounts.switch_profile(&sam, kid.id, Some("9876")).await.unwrap();
    let as_kid = SessionViewer { profile: kid.id, role: Role::Member, main: false, confirmed: false, ..sam };
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let asked = approve(&s, &as_kid, &started.code, sam.profile, None).await;
    assert!(matches!(asked, Err(AccountsError::PinNeeded)), "{asked:?}");
    let wrong = approve(&s, &as_kid, &started.code, sam.profile, Some("0000")).await;
    assert!(matches!(wrong, Err(AccountsError::WrongPin)), "{wrong:?}");
    approve(&s, &as_kid, &started.code, sam.profile, Some("1234")).await.unwrap();
    // As itself, nothing.
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    approve(&s, &as_kid, &started.code, kid.id, None).await.unwrap();
}

#[tokio::test]
async fn only_the_accounts_own_profiles_are_approved() {
    let s = setup().await;
    let sam = owner(&s).await;
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let other = uuid::Uuid::from_u128(42);
    let refused = approve(&s, &sam, &started.code, other, None).await;
    assert!(matches!(refused, Err(AccountsError::NotFound)), "{refused:?}");
}

#[tokio::test]
async fn turned_off_it_does_nothing() {
    let s = setup().await;
    let sam = owner(&s).await;
    assert!(s.accounts.quick_connect_on().await.unwrap(), "on by default");
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    approve(&s, &sam, &started.code, sam.profile, None).await.unwrap();
    s.accounts.set_quick_connect(false).await.unwrap();
    for refused in [
        s.accounts.start_quick_connect(&app(), address(), None).await.map(|_| ()),
        s.accounts.look_up_quick_connect(&sam, &started.code).await.map(|_| ()),
        s.accounts.quick_connect_sign_in(started.secret.expose(), "atv-1").await.map(|_| ()),
    ] {
        assert!(matches!(refused, Err(AccountsError::Forbidden(accounts::Forbid::QuickConnectOff))), "{refused:?}");
    }
    s.accounts.set_quick_connect(true).await.unwrap();
    let gone = s.accounts.quick_connect_sign_in(started.secret.expose(), "atv-1").await;
    assert!(matches!(gone, Err(AccountsError::NotFound)), "codes waiting went: {gone:?}");
}

#[tokio::test]
async fn starting_codes_is_limited_per_address_and_needs_a_device() {
    let s = setup().await;
    let nameless = AppDevice { device_id: String::new(), ..app() };
    let refused = s.accounts.start_quick_connect(&nameless, address(), None).await;
    assert!(matches!(refused, Err(AccountsError::Invalid { field: "device_id", .. })), "{refused:?}");
    for _ in 0..STARTS_FROM_AN_ADDRESS {
        s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    }
    let limited = s.accounts.start_quick_connect(&app(), address(), None).await;
    assert!(matches!(limited, Err(AccountsError::TooManyAttempts { .. })), "{limited:?}");
    s.accounts.start_quick_connect(&app(), Some("192.168.1.41".parse().unwrap()), None).await.unwrap();
}

#[tokio::test]
async fn a_code_given_again_isnt_approved_for_the_request_looked_up() {
    let s = setup().await;
    let sam = owner(&s).await;
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let looked = s.accounts.look_up_quick_connect(&sam, &started.code).await.unwrap();
    let other = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let mixed = s.accounts.approve_quick_connect(&sam, looked.id, &other.code, sam.profile, None).await;
    assert!(matches!(mixed, Err(AccountsError::CodeNotWaiting)), "{mixed:?}");
    s.accounts.approve_quick_connect(&sam, looked.id, &started.code, sam.profile, None).await.unwrap();
}

#[tokio::test]
async fn signing_out_everywhere_ends_codes_approved_and_not_used() {
    let s = setup().await;
    let sam = owner(&s).await;
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    approve(&s, &sam, &started.code, sam.profile, None).await.unwrap();
    s.accounts.sign_out_everywhere(&sam, sam.account).await.unwrap();
    let after = s.accounts.quick_connect_sign_in(started.secret.expose(), "atv-1").await;
    assert!(matches!(after, Err(AccountsError::NotFound)), "{after:?}");
}

#[tokio::test]
async fn starting_codes_counts_an_ipv6_64_as_one() {
    let s = setup().await;
    for n in 0..STARTS_FROM_AN_ADDRESS {
        let address = format!("2001:db8:1:2::{:x}", n + 1).parse().ok();
        s.accounts.start_quick_connect(&app(), address, None).await.unwrap();
    }
    let limited = s.accounts.start_quick_connect(&app(), "2001:db8:1:2::ffff".parse().ok(), None).await;
    assert!(matches!(limited, Err(AccountsError::TooManyAttempts { .. })), "{limited:?}");
}

#[tokio::test]
async fn codes_waiting_are_bounded_per_network() {
    let s = setup().await;
    let from = |n: u32| Some(IpAddr::from([203, 0, 113, u8::try_from(n).unwrap()]));
    let mut started = 0;
    let mut refused = None;
    'addresses: for n in 1..=10 {
        for _ in 0..STARTS_FROM_AN_ADDRESS {
            match s.accounts.start_quick_connect(&app(), from(n), None).await {
                Ok(_) => started += 1,
                Err(err) => {
                    refused = Some(err);
                    break 'addresses;
                }
            }
        }
    }
    assert_eq!(started, 100, "at most 100 from one network");
    assert!(matches!(refused, Some(AccountsError::TooManyAttempts { .. })), "{refused:?}");
    // Another network, and home, still get theirs.
    s.accounts.start_quick_connect(&app(), Some(IpAddr::from([198, 51, 100, 7])), None).await.unwrap();
    s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
}

#[tokio::test]
async fn an_approval_is_undone_before_and_after_its_app_signs_in() {
    let s = setup().await;
    let sam = owner(&s).await;
    // Before: the app never signs in.
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let request = s.accounts.look_up_quick_connect(&sam, &started.code).await.unwrap().id;
    s.accounts.approve_quick_connect(&sam, request, &started.code, sam.profile, None).await.unwrap();
    s.accounts.undo_quick_connect(&sam, request).await.unwrap();
    let signed_in = s.accounts.quick_connect_sign_in(started.secret.expose(), "atv-1").await;
    assert!(matches!(signed_in, Err(AccountsError::NotFound)), "{signed_in:?}");
    let again = s.accounts.undo_quick_connect(&sam, request).await;
    assert!(matches!(again, Err(AccountsError::NotFound)), "nothing left to undo: {again:?}");

    // After: the app it signed in ends.
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let request = s.accounts.look_up_quick_connect(&sam, &started.code).await.unwrap().id;
    s.accounts.approve_quick_connect(&sam, request, &started.code, sam.profile, None).await.unwrap();
    let signed_in = s.accounts.quick_connect_sign_in(started.secret.expose(), "atv-1").await.unwrap();
    assert!(s.accounts.jellyfin_token(signed_in.token.expose()).await.unwrap().is_some());
    let mut ended = s.accounts.sign_ins_ended();
    ended.mark_unchanged();
    s.accounts.undo_quick_connect(&sam, request).await.unwrap();
    assert!(s.accounts.jellyfin_token(signed_in.token.expose()).await.unwrap().is_none());
    assert!(ended.has_changed().unwrap(), "what holds it open is told");

    // Signed in longer ago than straight after: Apps and devices ends it.
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let request = s.accounts.look_up_quick_connect(&sam, &started.code).await.unwrap().id;
    s.accounts.approve_quick_connect(&sam, request, &started.code, sam.profile, None).await.unwrap();
    s.accounts.quick_connect_sign_in(started.secret.expose(), "atv-1").await.unwrap();
    s.clock.advance(UNDO_WITHIN + Duration::from_secs(1));
    let late = s.accounts.undo_quick_connect(&sam, request).await;
    assert!(matches!(late, Err(AccountsError::NotFound)), "{late:?}");
}

#[tokio::test]
async fn only_who_approved_it_or_the_main_profile_undoes_an_approval() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = s.accounts.add_profile(&sam, sam.account, "Kid").await.unwrap();
    let kid = SessionViewer { profile: kid.id, role: Role::Member, main: false, confirmed: false, ..sam };
    let started = s.accounts.start_quick_connect(&app(), address(), None).await.unwrap();
    let request = s.accounts.look_up_quick_connect(&sam, &started.code).await.unwrap().id;
    s.accounts.approve_quick_connect(&sam, request, &started.code, kid.profile, None).await.unwrap();
    let by_kid = s.accounts.undo_quick_connect(&kid, request).await;
    assert!(matches!(by_kid, Err(AccountsError::NotFound)), "{by_kid:?}");
    s.accounts.undo_quick_connect(&sam, request).await.unwrap();
}
