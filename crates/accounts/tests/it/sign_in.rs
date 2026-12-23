//! The first account, signing in, and sessions.

#![allow(clippy::unwrap_used)]

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use accounts::{Accounts, AccountsError, Device, Role};
use context::{Clock, Context, ManualClock, SeededRandom};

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
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(11)));
    let accounts = Accounts::new(context, db.clone());
    Setup { _dir: dir, db, clock, accounts }
}

fn device(address: &str) -> Device {
    Device {
        user_agent: "Firefox".into(),
        address: Some(address.parse::<IpAddr>().unwrap()),
        path_home: None,
        address_outside: true,
    }
}

const PASSWORD: &str = "correct horse battery";

/// Sets the server up with the owner "Sam".
async fn with_owner(s: &Setup) -> accounts::SignedIn {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    s.accounts.setup(&code, "Sam", PASSWORD, None, &device("192.168.1.2")).await.unwrap()
}

/// The writer may be busy for seconds: administration waits for it only
/// when its confirmation is due to be extended, at most once a minute.
#[tokio::test]
async fn administration_confirmed_just_now_doesnt_wait_for_the_writer() {
    let s = setup().await;
    let token = with_owner(&s).await.token;
    let viewer = async || s.accounts.session(token.expose()).await.unwrap().unwrap();
    let busy = s.db.write().await.unwrap();
    let sam = viewer().await;
    let asked = tokio::time::timeout(Duration::from_secs(20), s.accounts.administration(&sam)).await;
    asked.expect("nothing to write").unwrap();
    drop(busy);

    // Two minutes on it's extended: confirmed 4 hours from then, no longer.
    s.clock.advance(Duration::from_secs(120));
    s.accounts.administration(&viewer().await).await.unwrap();
    s.clock.advance(Duration::from_secs(4 * 3600 - 1));
    assert!(viewer().await.confirmed);
    s.clock.advance(Duration::from_secs(1));
    let lapsed = viewer().await;
    assert!(!lapsed.confirmed);
    assert!(matches!(s.accounts.administration(&lapsed).await, Err(AccountsError::ConfirmationRequired)));
}

#[tokio::test]
async fn the_first_account_needs_the_setup_code_and_is_the_owner() {
    let s = setup().await;
    assert!(s.accounts.setup_needed().await.unwrap());
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    assert_eq!(code.len(), 14, "{code}");
    assert_eq!(s.accounts.setup_code().await.unwrap().unwrap(), code, "the same until it's used");

    let wrong = s.accounts.setup("AAAA-AAAA-AAAA", "Sam", PASSWORD, None, &device("10.0.0.1")).await;
    assert!(matches!(wrong, Err(AccountsError::WrongCode)), "{wrong:?}");
    let weak = s.accounts.setup(&code, "Sam", "password1", None, &device("10.0.0.1")).await;
    assert!(matches!(weak, Err(AccountsError::Invalid { field: "password", .. })), "{weak:?}");

    // Typed in lower case, without dashes.
    let typed = code.replace('-', "").to_lowercase();
    let signed_in = s.accounts.setup(&typed, " Sam ", PASSWORD, Some("Sam's"), &device("10.0.0.1")).await.unwrap();
    assert_eq!(signed_in.me.account_name, "Sam");
    assert_eq!(signed_in.me.profile_name, "Sam's");
    assert_eq!(signed_in.me.role, Role::Owner);
    assert!(!s.accounts.setup_needed().await.unwrap());
    assert_eq!(s.accounts.setup_code().await.unwrap(), None);
    let again = s.accounts.setup(&code, "Alex", PASSWORD, None, &device("10.0.0.1")).await;
    assert!(matches!(again, Err(AccountsError::SetupDone)), "{again:?}");

    let viewer = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    assert_eq!((viewer.account, viewer.profile), (signed_in.me.account, signed_in.me.profile));
    assert!(viewer.role.is_admin() && viewer.confirmed, "signing in counts as confirming");
}

#[tokio::test]
async fn wrong_setup_codes_are_limited_by_address() {
    let s = setup().await;
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    for _ in 0..5 {
        let wrong = s.accounts.setup("AAAA-AAAA-AAAA", "Sam", PASSWORD, None, &device("10.0.0.1")).await;
        assert!(matches!(wrong, Err(AccountsError::WrongCode)));
    }
    let held = s.accounts.setup(&code, "Sam", PASSWORD, None, &device("10.0.0.1")).await;
    assert!(matches!(held, Err(AccountsError::TooManyAttempts { .. })), "even the right code waits: {held:?}");
    s.accounts.setup(&code, "Sam", PASSWORD, None, &device("10.0.0.2")).await.unwrap();
}

#[tokio::test]
async fn signing_in_with_the_password() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let signed_in = s.accounts.sign_in("SAM", PASSWORD, &device("10.0.0.5")).await.unwrap();
    assert_eq!(signed_in.me.profile, owner.me.profile, "the main profile");
    assert_ne!(signed_in.token, owner.token, "a session of its own");
    assert!(format!("{:?}", signed_in.token).contains('…'), "a token never prints");

    for (name, password) in [("Sam", "wrong password"), ("Nobody", PASSWORD)] {
        let wrong = s.accounts.sign_in(name, password, &device("10.0.0.5")).await;
        assert!(matches!(wrong, Err(AccountsError::WrongNameOrPassword)), "{name}: {wrong:?}");
    }
}

#[tokio::test]
async fn failures_are_limited_from_each_address_and_from_all() {
    let s = setup().await;
    with_owner(&s).await;
    for _ in 0..5 {
        assert!(s.accounts.sign_in("Sam", "wrong password", &device("10.0.0.6")).await.is_err());
    }
    let held = s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.6")).await;
    assert!(matches!(held, Err(AccountsError::TooManyAttempts { .. })), "{held:?}");
    s.accounts
        .sign_in("Sam", PASSWORD, &device("10.0.0.7"))
        .await
        .expect("someone guessing elsewhere doesn't lock Sam out");

    // 50 from all addresses: then every address waits.
    for n in 0..45 {
        let _ = s.accounts.sign_in("Sam", "wrong password", &device(&format!("10.1.{}.{}", n / 4, n % 4 + 1))).await;
    }
    let notices = attack_notices(&s, "security", "account_attacked", 2).await;
    assert_eq!(notices, 2, "the one address and then all addresses");
    let everywhere = s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.8")).await;
    assert!(matches!(everywhere, Err(AccountsError::TooManyAttempts { .. })), "{everywhere:?}");
    s.clock.advance(Duration::from_secs(15 * 60));
    s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.8")).await.expect("after the window");
}

#[tokio::test]
async fn failures_across_every_name_are_limited_from_an_address_thats_surely_the_clients() {
    let s = setup().await;
    with_owner(&s).await;
    // A password tried on 20 names, four failures each at most.
    for n in 0..20 {
        let wrong = s.accounts.sign_in(&format!("name{}", n % 5), "spring2026!", &device("203.0.113.9")).await;
        assert!(matches!(wrong, Err(AccountsError::WrongNameOrPassword)), "{n}: {wrong:?}");
    }
    let held = s.accounts.sign_in("Sam", PASSWORD, &device("203.0.113.9")).await;
    assert!(matches!(held, Err(AccountsError::TooManyAttempts { .. })), "any name waits: {held:?}");
    s.accounts.sign_in("Sam", PASSWORD, &device("203.0.113.10")).await.expect("another address doesn't");

    // A public IPv6 address counts by its /64.
    for n in 0..20 {
        let address = format!("2001:db8:5:6::{:x}", n + 1);
        assert!(s.accounts.sign_in(&format!("other{n}"), "spring2026!", &device(&address)).await.is_err());
    }
    let held = s.accounts.sign_in("Sam", PASSWORD, &device("2001:db8:5:6::ff")).await;
    assert!(matches!(held, Err(AccountsError::TooManyAttempts { .. })), "{held:?}");

    // Behind a proxy that isn't named, everyone shares its address: not
    // limited across names there, as it would hold everyone behind it.
    let behind = Device { address_outside: false, ..device("192.168.1.50") };
    for n in 0..25 {
        assert!(s.accounts.sign_in(&format!("guess{n}"), "spring2026!", &behind).await.is_err());
    }
    s.accounts.sign_in("Sam", PASSWORD, &behind).await.expect("not held across names");
    let notices = attack_notices(&s, "account_attacked", "", 2).await;
    assert_eq!(notices, 2, "only the public IPv4 and IPv6 networks");

    s.clock.advance(Duration::from_secs(15 * 60));
    s.accounts.sign_in("Sam", PASSWORD, &device("203.0.113.9")).await.expect("after the window");
}

#[tokio::test]
async fn a_wait_says_the_longest_of_the_limits_holding_it() {
    let s = setup().await;
    with_owner(&s).await;
    // Sam's 50 from all addresses, now: held for 15 minutes.
    for n in 0..50 {
        let _ = s.accounts.sign_in("Sam", "wrong password", &device(&format!("198.51.100.{}", n + 1))).await;
    }
    s.clock.advance(Duration::from_secs(10 * 60));
    // One address's 20 across names, 10 minutes on: held for 15 more.
    for n in 0..20 {
        let _ = s.accounts.sign_in(&format!("name{n}"), "spring2026!", &device("203.0.113.20")).await;
    }
    match s.accounts.sign_in("Sam", PASSWORD, &device("203.0.113.20")).await {
        Err(AccountsError::TooManyAttempts { retry_after }) => {
            assert!(
                retry_after > Duration::from_secs(10 * 60),
                "the longer wait, not Sam's 5 minutes: {retry_after:?}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn names_and_passwords_longer_than_any_are_refused_before_they_count() {
    let s = setup().await;
    with_owner(&s).await;
    let long_name = "n".repeat(accounts::NAME_AT_MOST + 1);
    let long_password = "p".repeat(accounts::PASSWORD_AT_MOST + 1);
    for _ in 0..10 {
        let name = s.accounts.sign_in(&long_name, PASSWORD, &device("10.0.0.6")).await;
        assert!(matches!(name, Err(AccountsError::WrongNameOrPassword)), "{name:?}");
        let password = s.accounts.sign_in("Sam", &long_password, &device("10.0.0.6")).await;
        assert!(matches!(password, Err(AccountsError::WrongNameOrPassword)), "{password:?}");
    }
    s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.6")).await.expect("none of them was counted");
}

#[tokio::test]
async fn a_sign_in_dropped_mid_check_uses_no_attempt() {
    let s = setup().await;
    with_owner(&s).await;
    // Each is polled once, then dropped, as a request is when its client
    // goes or its time runs out: counted, then taken back.
    for _ in 0..10 {
        let from = device("10.0.0.6");
        let _ = tokio::time::timeout(Duration::ZERO, s.accounts.sign_in("Sam", PASSWORD, &from)).await;
    }
    s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.6")).await.expect("no attempt was used up");
}

#[tokio::test]
async fn guesses_sent_at_once_are_limited_too() {
    let s = setup().await;
    with_owner(&s).await;
    let guesses = (0..20).map(|n| {
        let accounts = s.accounts.clone();
        tokio::spawn(async move { accounts.sign_in("Sam", &format!("guess number {n}"), &device("10.0.0.6")).await })
    });
    let mut checked = 0;
    for guess in guesses {
        match guess.await.unwrap() {
            Err(AccountsError::WrongNameOrPassword) => checked += 1,
            Err(AccountsError::TooManyAttempts { .. }) => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(checked, 5, "only 5 were checked");
}

#[tokio::test]
async fn a_session_ends_when_idle_a_month_or_a_year_old() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let token = owner.token.expose().to_owned();

    s.clock.advance(Duration::from_secs(29 * 24 * 3600));
    let viewer = s.accounts.session(&token).await.unwrap().unwrap();
    assert!(!viewer.confirmed, "confirming lasts 4 hours");
    for _ in 0..12 {
        s.clock.advance(Duration::from_secs(29 * 24 * 3600));
        if s.accounts.session(&token).await.unwrap().is_none() {
            break;
        }
    }
    assert!(s.accounts.session(&token).await.unwrap().is_none(), "used every month, it still ends within a year");

    let fresh = s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.9")).await.unwrap();
    s.clock.advance(Duration::from_secs(31 * 24 * 3600));
    assert!(s.accounts.session(fresh.token.expose()).await.unwrap().is_none(), "idle 31 days");
}

#[tokio::test]
async fn a_sessions_use_is_recorded_without_holding_up_the_request() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let token = owner.token.expose().to_owned();
    let last_used = || async {
        sqlx::query_scalar::<_, i64>("SELECT last_used FROM sessions").fetch_one(s.db.read()).await.unwrap()
    };
    let made = last_used().await;
    // Used while the writer is busy: it answers at once, and its use counts.
    let busy = s.db.write().await.unwrap();
    s.clock.advance(Duration::from_secs(29 * 24 * 3600));
    let found = tokio::time::timeout(Duration::from_secs(5), s.accounts.session(&token)).await;
    assert!(found.unwrap().unwrap().is_some(), "answered without the writer");
    s.clock.advance(Duration::from_secs(29 * 24 * 3600));
    assert!(s.accounts.session(&token).await.unwrap().is_some(), "used 29 days ago, not 58");
    assert_eq!(last_used().await, made, "not written yet");
    drop(busy);
    // Written once the writer's free, the latest use kept whichever lands last.
    becomes(last_used, made + 58 * 24 * 3600 * 1000).await;
}

/// The Devices page and the accounts list say when a sign-in was last used
/// with the uses not written yet, in the order they were used.
#[tokio::test]
async fn a_use_not_written_yet_shows_where_uses_are_listed() {
    const DAY: u64 = 24 * 3600;
    let s = setup().await;
    let started = s.clock.now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let after = |secs: u64| i64::try_from((started + Duration::from_secs(secs)).as_millis()).unwrap();
    let owner = with_owner(&s).await;
    let first = owner.token.expose().to_owned();
    let viewer = s.accounts.session(&first).await.unwrap().unwrap();
    let password = s.accounts.make_app_password(&viewer, "Home Assistant").await.unwrap();
    let app = |id: &str| accounts::AppDevice { device_id: id.into(), ..Default::default() };
    let secret = password.password.expose().to_owned();
    let tv = s.accounts.jellyfin_sign_in("Sam", &secret, &app("tv"), &device("10.0.0.9")).await.unwrap();
    s.clock.advance(Duration::from_secs(DAY));
    let phone = s.accounts.jellyfin_sign_in("Sam", PASSWORD, &app("phone"), &device("10.0.0.9")).await.unwrap();
    let second = s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.9")).await.unwrap();
    let second = s.accounts.session(second.token.expose()).await.unwrap().unwrap().session;

    // The first browser and the first app are used while the writer's busy,
    // the app the later.
    let busy = s.db.write().await.unwrap();
    s.clock.advance(Duration::from_secs(DAY));
    let used = after(2 * DAY);
    s.accounts.session(&first).await.unwrap().unwrap();
    s.clock.advance(Duration::from_secs(3600));
    let app_used = after(2 * DAY + 3600);
    s.accounts.jellyfin_token(tv.token.expose()).await.unwrap().unwrap();

    let sessions = s.accounts.sessions(&viewer, viewer.account).await.unwrap();
    assert_eq!(sessions.iter().map(|s| s.id).collect::<Vec<_>>(), [viewer.session, second], "the last used first");
    assert_eq!(sessions[0].last_used, used);
    let apps = s.accounts.apps(&viewer).await.unwrap();
    assert_eq!(apps.jellyfin.iter().map(|a| a.id).collect::<Vec<_>>(), [tv.id, phone.id]);
    assert_eq!(apps.jellyfin[0].last_used, app_used);
    let password = &apps.app_passwords[0];
    assert_eq!((password.last_used, password.apps), (Some(app_used), 1), "as its app was");
    let account = s.accounts.account(&viewer, viewer.account).await.unwrap();
    assert_eq!(account.last_seen, Some(app_used), "by its latest sign-in");

    // Idle too long as the database has it, but used since.
    s.clock.advance(Duration::from_secs(29 * DAY));
    let sessions = s.accounts.sessions(&viewer, viewer.account).await.unwrap();
    assert_eq!(sessions.iter().map(|s| s.id).collect::<Vec<_>>(), [viewer.session]);
    drop(busy);
}

/// Waits for what's written beside a request: until `read` finds `wanted`.
async fn becomes<T: PartialEq + std::fmt::Debug>(read: impl AsyncFn() -> T, wanted: T) {
    let mut found = read().await;
    for _ in 0..500 {
        if found == wanted {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        found = read().await;
    }
    assert_eq!(found, wanted);
}

/// As a session's: an app's requests, by its token or by its id (a media
/// source's), never wait for the writer.
#[tokio::test]
async fn a_jellyfin_tokens_use_is_recorded_without_holding_up_the_request() {
    const DAY: u64 = 24 * 3600;
    let s = setup().await;
    with_owner(&s).await;
    let app = accounts::AppDevice::default();
    let signed_in = s.accounts.jellyfin_sign_in("Sam", PASSWORD, &app, &device("10.0.0.9")).await.unwrap();
    let (token, id) = (signed_in.token.expose().to_owned(), signed_in.id);
    let last_used = || async {
        sqlx::query_scalar::<_, i64>("SELECT last_used FROM jellyfin_tokens").fetch_optional(s.db.read()).await.unwrap()
    };
    let made = last_used().await.unwrap();
    let busy = s.db.write().await.unwrap();
    s.clock.advance(Duration::from_secs(179 * DAY));
    let found = tokio::time::timeout(Duration::from_secs(5), s.accounts.jellyfin_token(&token)).await;
    assert!(found.unwrap().unwrap().is_some(), "answered without the writer");
    // A use counts at once, whichever way it's asked next.
    s.clock.advance(Duration::from_secs(179 * DAY));
    let found = tokio::time::timeout(Duration::from_secs(5), s.accounts.jellyfin_token_by_id(id)).await;
    assert!(found.unwrap().unwrap().is_some(), "used 179 days ago, not 358");
    s.clock.advance(Duration::from_secs(179 * DAY));
    assert!(s.accounts.jellyfin_token_checked(&token).await.unwrap().is_some());
    assert_eq!(last_used().await, Some(made), "not written yet");
    drop(busy);
    // Written once the writer's free, the latest use kept whichever lands
    // last; a check isn't a use.
    becomes(last_used, Some(made + 358 * DAY as i64 * 1000)).await;

    // Idle too long, it's refused at once too, and removed beside.
    let busy = s.db.write().await.unwrap();
    s.clock.advance(Duration::from_secs(2 * DAY));
    let found = tokio::time::timeout(Duration::from_secs(5), s.accounts.jellyfin_token(&token)).await;
    assert!(found.unwrap().unwrap().is_none(), "idle 181 days");
    drop(busy);
    becomes(last_used, None).await;
}

#[tokio::test]
async fn checking_a_session_untouched_doesnt_keep_it_alive() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let token = owner.token.expose().to_owned();
    // Checked every few days, as a socket would, it still ends idle.
    for _ in 0..7 {
        s.clock.advance(Duration::from_secs(4 * 24 * 3600));
        assert!(s.accounts.session_untouched(&token).await.unwrap().is_some());
    }
    s.clock.advance(Duration::from_secs(3 * 24 * 3600));
    assert!(s.accounts.session_untouched(&token).await.unwrap().is_none(), "idle 31 days, checked or not");
    assert!(s.accounts.session(&token).await.unwrap().is_none());
}

#[tokio::test]
async fn signing_out_ends_the_session_at_once() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    s.accounts.sign_out(owner.token.expose()).await.unwrap();
    assert!(s.accounts.session(owner.token.expose()).await.unwrap().is_none());
    assert!(s.accounts.session("not a token").await.unwrap().is_none());
}

#[tokio::test]
async fn a_disabled_account_can_neither_sign_in_nor_use_its_sessions() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET disabled = 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(s.accounts.session(owner.token.expose()).await.unwrap().is_none());
    let wrong = s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.5")).await;
    assert!(matches!(wrong, Err(AccountsError::WrongNameOrPassword)));
}

#[tokio::test]
async fn the_token_and_password_are_never_stored_as_they_are() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let stored: Vec<(Vec<u8>, String)> =
        sqlx::query_as("SELECT s.token_hash, a.password_hash FROM sessions s JOIN accounts a ON a.id = s.account_id")
            .fetch_all(s.db.read())
            .await
            .unwrap();
    for (token_hash, password_hash) in stored {
        assert_eq!(token_hash.len(), 32);
        assert!(!String::from_utf8_lossy(&token_hash).contains(owner.token.expose()));
        assert!(password_hash.starts_with("$argon2id$") && !password_hash.contains(PASSWORD));
    }
}

#[tokio::test]
async fn a_password_an_administrator_set_holds_the_account_until_its_changed() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let viewer = s.accounts.session(owner.token.expose()).await.unwrap().unwrap();
    let given = "cedar-pebble-73-harbor";
    s.accounts.make_account(&viewer, "grandad", given, None).await.unwrap();
    let signed_in = s.accounts.sign_in("grandad", given, &device("10.0.0.9")).await.unwrap();
    let token = signed_in.token.expose().to_owned();
    let needed = |viewer: Option<accounts::SessionViewer>| viewer.unwrap().password_change_needed;
    assert!(needed(s.accounts.session(&token).await.unwrap()));
    assert!(!needed(s.accounts.session(owner.token.expose()).await.unwrap()), "the owner's isn't held");
    // A Jellyfin app can't change it, so it can't sign in with it.
    let app = accounts::AppDevice::default();
    assert!(matches!(
        s.accounts.jellyfin_sign_in("grandad", given, &app, &device("10.0.0.9")).await,
        Err(AccountsError::Forbidden(accounts::Forbid::PasswordChangeNeeded))
    ));
    let grandad = s.accounts.session(&token).await.unwrap().unwrap();
    s.accounts.change_password(&grandad, given, None, "a new one of my own", true, &device("10.0.0.9")).await.unwrap();
    assert!(!needed(s.accounts.session(&token).await.unwrap()));
    assert!(s.accounts.jellyfin_sign_in("grandad", "a new one of my own", &app, &device("10.0.0.9")).await.is_ok());
}

#[tokio::test]
async fn an_ended_session_is_no_longer_held_for_its_password() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let viewer = s.accounts.session(owner.token.expose()).await.unwrap().unwrap();
    s.accounts.make_account(&viewer, "grandad", "cedar-pebble-73-harbor", None).await.unwrap();
    let signed_in = s.accounts.sign_in("grandad", "cedar-pebble-73-harbor", &device("10.0.0.9")).await.unwrap();
    s.clock.advance(Duration::from_secs(31 * 24 * 3600));
    // Ended, so the route says sign in, not that a password must change.
    assert_eq!(s.accounts.session(signed_in.token.expose()).await.unwrap(), None);
}

#[tokio::test]
async fn a_token_of_an_account_holding_for_its_password_opens_nothing() {
    let s = setup().await;
    let owner = with_owner(&s).await;
    let viewer = s.accounts.session(owner.token.expose()).await.unwrap().unwrap();
    s.accounts.make_account(&viewer, "grandad", "cedar-pebble-73-harbor", None).await.unwrap();
    let grandad = s.accounts.sign_in("grandad", "cedar-pebble-73-harbor", &device("10.0.0.9")).await.unwrap();
    let grandad = s.accounts.session(grandad.token.expose()).await.unwrap().unwrap();
    s.accounts
        .change_password(&grandad, "cedar-pebble-73-harbor", None, "a new one of my own", true, &device("10.0.0.9"))
        .await
        .unwrap();
    let app = accounts::AppDevice::default();
    let signed_in =
        s.accounts.jellyfin_sign_in("grandad", "a new one of my own", &app, &device("10.0.0.9")).await.unwrap();
    let token = signed_in.token.expose().to_owned();
    assert!(s.accounts.jellyfin_token(&token).await.unwrap().is_some());
    // Setting the password ends the account's tokens; one made by any
    // other way since, or a token of another kind, holds as a session does.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE accounts SET password_change_needed = 1 WHERE name = 'grandad'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(s.accounts.jellyfin_token(&token).await.unwrap().is_none());
    assert!(s.accounts.jellyfin_token_by_id(signed_in.id).await.unwrap().is_none());
}

/// How many of these notices were written, waiting for `least`. Failures
/// are told in the background, so give one too many time to show.
async fn attack_notices(s: &Setup, kind: &str, detail: &str, least: i64) -> i64 {
    let count = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM notification_events WHERE kind=?1 AND subject IS NULL AND detail=?2",
        )
        .bind(kind)
        .bind(detail)
        .fetch_one(s.db.read())
        .await
        .unwrap()
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while count().await < least {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    count().await
}

#[tokio::test]
async fn steady_guessing_is_told_once_for_each_address_up_to_five_a_day() {
    let s = setup().await;
    with_owner(&s).await;
    let guess = |from: &'static str| {
        let s = &s;
        async move {
            for _ in 0..5 {
                let wrong = s.accounts.sign_in("Sam", "wrong password", &device(from)).await;
                assert!(matches!(wrong, Err(AccountsError::WrongNameOrPassword)), "{wrong:?}");
            }
        }
    };
    let told = |least| attack_notices(&s, "security", "account_attacked", least);
    for _ in 0..4 {
        guess("10.0.0.6").await;
        s.clock.advance(Duration::from_secs(15 * 60));
    }
    assert_eq!(told(1).await, 1);
    // The right password in between doesn't start it over.
    s.accounts.sign_in("Sam", PASSWORD, &device("10.0.0.6")).await.unwrap();
    guess("10.0.0.6").await;
    assert_eq!(told(1).await, 1);
    guess("10.0.0.7").await;
    assert_eq!(told(2).await, 2, "someone else isn't hidden behind it");
    s.clock.advance(Duration::from_secs(60 * 60));
    guess("10.0.0.6").await;
    assert_eq!(told(3).await, 3, "after an hour without");
    guess("2001:db8:5:6::1").await;
    guess("2001:db8:5:6::2").await;
    assert_eq!(told(4).await, 4, "one home's");
    for from in ["10.0.0.8", "10.0.0.9", "10.0.0.10"] {
        guess(from).await;
    }
    assert_eq!(told(6).await, 6, "no more than five addresses");
    assert_eq!(attack_notices(&s, "account_attacked", "", 6).await, 6, "administrators too");
    s.clock.advance(Duration::from_secs(24 * 60 * 60));
    guess("10.0.0.12").await;
    assert_eq!(told(7).await, 7, "the next day");
}

#[tokio::test]
async fn a_browser_signed_out_from_elsewhere_is_new_again() {
    let s = setup().await;
    with_owner(&s).await;
    let browser = |digit: &str| Device {
        user_agent: accounts::UserAgent::new("Firefox", Some(&digit.repeat(32))),
        ..device("10.0.0.5")
    };
    let sign_in = |digit: &'static str| {
        let (s, browser) = (&s, browser(digit));
        async move {
            let signed = s.accounts.sign_in("Sam", PASSWORD, &browser).await.unwrap();
            s.accounts.session(signed.token.expose()).await.unwrap().map(|v| (v, signed.token)).unwrap()
        }
    };
    let told = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM notification_events WHERE detail LIKE '%Browser%'")
            .fetch_one(s.db.read())
            .await
            .unwrap()
    };
    let (mine, _) = sign_in("a").await;
    let (_, token) = sign_in("b").await;
    let before = told().await;
    s.accounts.sign_out(token.expose()).await.unwrap();
    let (other, _) = sign_in("b").await;
    assert_eq!(told().await, before, "signing out keeps it known");

    s.accounts.end_session(&mine, mine.account, other.session).await.unwrap();
    sign_in("b").await;
    assert_eq!(told().await, before + 1, "ending its session doesn't");

    s.accounts.sign_out_everywhere(&mine, mine.account).await.unwrap();
    sign_in("a").await;
    assert_eq!(told().await, before + 1, "the browser that asked stays signed in, and known");
    sign_in("b").await;
    assert_eq!(told().await, before + 2);
}
