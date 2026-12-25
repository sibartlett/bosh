//! App passwords' rules (accounts.md#apps-and-tools): made by a profile for
//! itself and shown once, typed with the account's name in the
//! Jellyfin-compatible API's sign-in alone, for the profile it was made
//! for; wrong ones count against the password's limits; ending one ends its
//! apps, and signing out everywhere ends them all. And who sees what in
//! Apps and devices.

#![allow(clippy::unwrap_used)]

use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use accounts::app_passwords::{APP_PASSWORDS_AT_MOST, SignedInBy};
use accounts::household::AccountChange;
use accounts::{Accounts, AccountsError, AppDevice, Clash, Device, Forbid, Role, SessionViewer};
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
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(11)));
    let accounts = Accounts::new(context, db.clone());
    Setup { _dir: dir, db, clock, accounts }
}

fn device() -> Device {
    Device {
        user_agent: "HomeAssistant/2026.11".into(),
        address: Some("192.168.1.9".parse::<IpAddr>().unwrap()),
        path_home: None,
        address_outside: true,
    }
}

fn home_assistant() -> AppDevice {
    AppDevice {
        app: "Home Assistant".into(),
        device: "Home Assistant".into(),
        device_id: "ha-0123".into(),
        version: "2026.11.0".into(),
    }
}

async fn owner(s: &Setup) -> SessionViewer {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let signed_in = s.accounts.setup(&code, "Sam", PASSWORD, None, &device()).await.unwrap();
    s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap()
}

/// `sam`'s account with a second profile, Kid, and a session on it.
async fn with_kid(s: &Setup, sam: &SessionViewer) -> SessionViewer {
    let kid = s.accounts.add_profile(sam, sam.account, "Kid").await.unwrap();
    SessionViewer { profile: kid.id, role: Role::Member, main: false, confirmed: false, ..*sam }
}

#[tokio::test]
async fn an_app_password_signs_a_jellyfin_app_in_as_its_profile() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = with_kid(&s, &sam).await;
    let made = s.accounts.make_app_password(&kid, " Home Assistant ").await.unwrap();
    let password = made.password.expose().to_owned();
    assert_eq!(password.len(), 29, "24 characters in 6 groups: {password}");
    assert_eq!(password.split('-').count(), 6);
    assert_eq!(made.app_password.name, "Home Assistant");
    assert_eq!((made.app_password.profile, made.app_password.last_used), (kid.profile, None));
    assert!(!format!("{made:?}").contains(&password), "never printed");

    // Typed with the account's name, any case, dashes or not.
    let signed_in =
        s.accounts.jellyfin_sign_in("sam", &password.to_uppercase(), &home_assistant(), &device()).await.unwrap();
    assert_eq!(signed_in.me.profile, kid.profile, "the profile it was made for, not the main one");
    assert!(!signed_in.me.main);
    let token = s.accounts.jellyfin_token(signed_in.token.expose()).await.unwrap().unwrap();
    assert_eq!((token.profile, token.device_id.as_str()), (kid.profile, "ha-0123"));
    let plain = password.replace('-', "");
    let again = s.accounts.jellyfin_sign_in("Sam", &plain, &home_assistant(), &device()).await.unwrap();
    assert_eq!(again.id, signed_in.id, "it goes on, by a new token");

    // Home Assistant signs in at each start, from the same device: one sign-in stays.
    let apps = s.accounts.apps(&sam).await.unwrap();
    assert_eq!(apps.jellyfin.len(), 1, "{apps:?}");
    let app = &apps.jellyfin[0];
    assert_eq!((app.app.as_str(), app.profile_name.as_str()), ("Home Assistant", "Kid"));
    assert_eq!(app.signed_in_by, SignedInBy::AppPassword { id: made.app_password.id, name: "Home Assistant".into() });
    assert_eq!(app.address, "192.168.1.9");
    assert_eq!(apps.app_passwords.len(), 1);
    assert_eq!(apps.app_passwords[0].apps, 1);
    assert!(apps.app_passwords[0].last_used.is_some());
    assert_eq!(s.accounts.jellyfin_token(signed_in.token.expose()).await.unwrap(), None, "replaced");

    // Nowhere else: not the web client's sign-in, nor where the password is asked again.
    let web = s.accounts.sign_in("sam", &password, &device()).await;
    assert!(matches!(web, Err(AccountsError::WrongNameOrPassword)), "{web:?}");
    let confirm = s.accounts.confirm(&sam, &password, None, &device(), false).await;
    assert!(matches!(confirm, Err(AccountsError::WrongPassword)), "{confirm:?}");
    // Not with another account's name.
    s.accounts.make_account(&sam, "alex", PASSWORD, None).await.unwrap();
    let elsewhere = s.accounts.jellyfin_sign_in("alex", &password, &home_assistant(), &device()).await;
    assert!(matches!(elsewhere, Err(AccountsError::WrongNameOrPassword)), "{elsewhere:?}");
    // The account's own password still signs in its main profile.
    let main = s.accounts.jellyfin_sign_in("sam", PASSWORD, &home_assistant(), &device()).await.unwrap();
    assert_eq!(main.me.profile, sam.profile);
}

#[tokio::test]
async fn an_app_password_stands_in_for_the_password_whatever_it_is() {
    // Two-step sign-in comes in phase 1d; what makes an app password work
    // for such an account is that it's checked apart from the password:
    // changed, with everything else left signed in, it still works.
    let s = setup().await;
    let sam = owner(&s).await;
    let made = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    s.accounts.change_password(&sam, PASSWORD, None, "a whole new password", false, &device()).await.unwrap();
    let signed_in = s.accounts.jellyfin_sign_in("sam", made.password.expose(), &home_assistant(), &device()).await;
    assert_eq!(signed_in.unwrap().me.profile, sam.profile);
}

#[tokio::test]
async fn ending_an_app_password_ends_its_apps() {
    let s = setup().await;
    let sam = owner(&s).await;
    let ha = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    let other = s.accounts.make_app_password(&sam, "Kodi").await.unwrap();
    let signed_in =
        s.accounts.jellyfin_sign_in("sam", ha.password.expose(), &home_assistant(), &device()).await.unwrap();
    let kodi = AppDevice { app: "Kodi".into(), device_id: "kodi-1".into(), ..AppDevice::default() };
    let kept = s.accounts.jellyfin_sign_in("sam", other.password.expose(), &kodi, &device()).await.unwrap();

    s.accounts.end_app_password(&sam, ha.app_password.id).await.unwrap();
    assert_eq!(s.accounts.jellyfin_token(signed_in.token.expose()).await.unwrap(), None);
    assert!(s.accounts.jellyfin_token(kept.token.expose()).await.unwrap().is_some(), "only its own");
    let again = s.accounts.jellyfin_sign_in("sam", ha.password.expose(), &home_assistant(), &device()).await;
    assert!(matches!(again, Err(AccountsError::WrongNameOrPassword)), "{again:?}");
    let twice = s.accounts.end_app_password(&sam, ha.app_password.id).await;
    assert!(matches!(twice, Err(AccountsError::NotFound)), "{twice:?}");
    let apps = s.accounts.apps(&sam).await.unwrap();
    assert_eq!(apps.app_passwords.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Kodi"]);
    assert_eq!(apps.jellyfin.len(), 1);

    // An app ended on its own leaves its app password.
    s.accounts.end_jellyfin_app(&sam, kept.id).await.unwrap();
    assert_eq!(s.accounts.jellyfin_token(kept.token.expose()).await.unwrap(), None);
    assert!(s.accounts.jellyfin_sign_in("sam", other.password.expose(), &kodi, &device()).await.is_ok());
}

#[tokio::test]
async fn signing_out_everywhere_ends_every_app_password() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = with_kid(&s, &sam).await;
    let mine = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    let kids = s.accounts.make_app_password(&kid, "Kodi").await.unwrap();
    let signed_in =
        s.accounts.jellyfin_sign_in("sam", mine.password.expose(), &home_assistant(), &device()).await.unwrap();

    s.accounts.sign_out_everywhere(&sam, sam.account).await.unwrap();
    assert_eq!(s.accounts.jellyfin_token(signed_in.token.expose()).await.unwrap(), None);
    for password in [&mine.password, &kids.password] {
        let refused = s.accounts.jellyfin_sign_in("sam", password.expose(), &home_assistant(), &device()).await;
        assert!(matches!(refused, Err(AccountsError::WrongNameOrPassword)), "{refused:?}");
    }
    assert_eq!(s.accounts.apps(&sam).await.unwrap(), accounts::app_passwords::Apps::default());
}

#[tokio::test]
async fn a_password_change_that_signs_out_elsewhere_ends_them_and_one_set_for_you_too() {
    let s = setup().await;
    let sam = owner(&s).await;
    let made = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    s.accounts.change_password(&sam, PASSWORD, None, "a whole new password", true, &device()).await.unwrap();
    let refused = s.accounts.jellyfin_sign_in("sam", made.password.expose(), &home_assistant(), &device()).await;
    assert!(matches!(refused, Err(AccountsError::WrongNameOrPassword)), "{refused:?}");

    // An administrator setting a member's password, or disabling them, ends theirs.
    let alex = s.accounts.make_account(&sam, "alex", PASSWORD, None).await.unwrap();
    let signed_in = s.accounts.sign_in("alex", PASSWORD, &device()).await.unwrap();
    let as_alex = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    let theirs = s.accounts.make_app_password(&as_alex, "Home Assistant").await.unwrap();
    s.accounts.set_password(&sam, alex.id, "another good password").await.unwrap();
    let refused = s.accounts.jellyfin_sign_in("alex", theirs.password.expose(), &home_assistant(), &device()).await;
    assert!(matches!(refused, Err(AccountsError::WrongNameOrPassword)), "{refused:?}");
}

#[tokio::test]
async fn a_disabled_account_s_app_passwords_sign_nothing_in() {
    let s = setup().await;
    let sam = owner(&s).await;
    let alex = s.accounts.make_account(&sam, "alex", PASSWORD, None).await.unwrap();
    let signed_in = s.accounts.sign_in("alex", PASSWORD, &device()).await.unwrap();
    let as_alex = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    let theirs = s.accounts.make_app_password(&as_alex, "Home Assistant").await.unwrap();
    let change = AccountChange { disabled: Some(true), ..AccountChange::default() };
    s.accounts.change_account(&sam, alex.id, change).await.unwrap();
    let refused = s.accounts.jellyfin_sign_in("alex", theirs.password.expose(), &home_assistant(), &device()).await;
    assert!(matches!(refused, Err(AccountsError::WrongNameOrPassword)), "{refused:?}");
}

#[tokio::test]
async fn wrong_app_passwords_count_against_the_passwords_limits() {
    let s = setup().await;
    let sam = owner(&s).await;
    let made = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    // Shaped like one, and not one: wrong like any password.
    let wrong = "abcd-efgh-jkmn-pqrs-tuvw-xyz2";
    for _ in 0..5 {
        let refused = s.accounts.jellyfin_sign_in("sam", wrong, &home_assistant(), &device()).await;
        assert!(matches!(refused, Err(AccountsError::WrongNameOrPassword)), "{refused:?}");
    }
    let limited = s.accounts.jellyfin_sign_in("sam", made.password.expose(), &home_assistant(), &device()).await;
    assert!(matches!(limited, Err(AccountsError::TooManyAttempts { .. })), "{limited:?}");
    let web = s.accounts.sign_in("sam", PASSWORD, &device()).await;
    assert!(matches!(web, Err(AccountsError::TooManyAttempts { .. })), "the same limits: {web:?}");

    s.clock.advance(Duration::from_secs(15 * 60 + 1));
    let signed_in = s.accounts.jellyfin_sign_in("sam", made.password.expose(), &home_assistant(), &device()).await;
    assert!(signed_in.is_ok(), "{signed_in:?}");
}

#[tokio::test]
async fn a_profile_has_at_most_25_and_each_is_named() {
    let s = setup().await;
    let sam = owner(&s).await;
    for name in ["", "   ", "tab\there", &"x".repeat(65)] {
        let refused = s.accounts.make_app_password(&sam, name).await;
        assert!(matches!(refused, Err(AccountsError::Invalid { field: "name", .. })), "{name:?}: {refused:?}");
    }
    for n in 0..APP_PASSWORDS_AT_MOST {
        s.accounts.make_app_password(&sam, &format!("App {n}")).await.unwrap();
    }
    let refused = s.accounts.make_app_password(&sam, "One more").await;
    assert!(matches!(refused, Err(AccountsError::Conflict(Clash::TooManyAppPasswords))), "{refused:?}");
    let kid = with_kid(&s, &sam).await;
    assert!(s.accounts.make_app_password(&kid, "Kodi").await.is_ok(), "each profile's own");
}

#[tokio::test]
async fn the_main_profile_sees_the_accounts_and_another_profile_its_own() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = with_kid(&s, &sam).await;
    let mine = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    let kids = s.accounts.make_app_password(&kid, "Kodi").await.unwrap();
    let ha = s.accounts.jellyfin_sign_in("sam", mine.password.expose(), &home_assistant(), &device()).await.unwrap();
    let kodi = AppDevice { app: "Kodi".into(), device_id: "kodi-1".into(), ..AppDevice::default() };
    let kodi = s.accounts.jellyfin_sign_in("sam", kids.password.expose(), &kodi, &device()).await.unwrap();

    let all = s.accounts.apps(&sam).await.unwrap();
    assert_eq!(all.app_passwords.len(), 2);
    assert_eq!(all.jellyfin.len(), 2);
    let own = s.accounts.apps(&kid).await.unwrap();
    assert_eq!(own.app_passwords.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Kodi"]);
    assert_eq!(own.jellyfin.iter().map(|a| a.id).collect::<Vec<_>>(), [kodi.id]);

    // Kid ends nothing of Sam's; Sam ends Kid's.
    let refused = s.accounts.end_app_password(&kid, mine.app_password.id).await;
    assert!(matches!(refused, Err(AccountsError::Forbidden(Forbid::NotYours))), "{refused:?}");
    let refused = s.accounts.end_jellyfin_app(&kid, ha.id).await;
    assert!(matches!(refused, Err(AccountsError::Forbidden(Forbid::NotYours))), "{refused:?}");
    s.accounts.end_jellyfin_app(&sam, kodi.id).await.unwrap();
    s.accounts.end_app_password(&sam, kids.app_password.id).await.unwrap();

    // Another account's are not there at all, even to an administrator.
    s.accounts.make_account(&sam, "alex", PASSWORD, None).await.unwrap();
    let signed_in = s.accounts.sign_in("alex", PASSWORD, &device()).await.unwrap();
    let alex = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    assert_eq!(s.accounts.apps(&alex).await.unwrap(), accounts::app_passwords::Apps::default());
    let theirs = s.accounts.make_app_password(&alex, "Home Assistant").await.unwrap();
    let refused = s.accounts.end_app_password(&sam, theirs.app_password.id).await;
    assert!(matches!(refused, Err(AccountsError::NotFound)), "{refused:?}");
    let refused = s.accounts.end_jellyfin_app(&alex, ha.id).await;
    assert!(matches!(refused, Err(AccountsError::NotFound)), "{refused:?}");
}

#[tokio::test]
async fn only_its_hash_is_kept() {
    let s = setup().await;
    let sam = owner(&s).await;
    let made = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    let plain = made.password.expose().replace('-', "");
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT password_hash FROM app_passwords").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(stored.len(), 32);
    assert!(!stored.windows(plain.len()).any(|w| w == plain.as_bytes()));
}

#[tokio::test]
async fn deleting_a_profile_ends_its_app_passwords() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = with_kid(&s, &sam).await;
    let kids = s.accounts.make_app_password(&kid, "Kodi").await.unwrap();
    s.accounts.delete_profile(&sam, kid.profile).await.unwrap();
    let refused = s.accounts.jellyfin_sign_in("sam", kids.password.expose(), &home_assistant(), &device()).await;
    assert!(matches!(refused, Err(AccountsError::WrongNameOrPassword)), "{refused:?}");
}

#[tokio::test]
async fn an_app_password_clears_no_failures_at_the_accounts_password() {
    // Any profile makes one, so signing in with it mustn't reset the limit
    // on guessing the account's password from the same address.
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = with_kid(&s, &sam).await;
    let kids = s.accounts.make_app_password(&kid, "Kodi").await.unwrap();
    for _ in 0..4 {
        assert!(s.accounts.sign_in("sam", "a guess at it", &device()).await.is_err());
    }
    s.accounts.jellyfin_sign_in("sam", kids.password.expose(), &home_assistant(), &device()).await.unwrap();
    assert!(s.accounts.sign_in("sam", "one more guess", &device()).await.is_err());
    let limited = s.accounts.sign_in("sam", PASSWORD, &device()).await;
    assert!(matches!(limited, Err(AccountsError::TooManyAttempts { .. })), "{limited:?}");
}

#[tokio::test]
async fn a_session_signed_out_makes_no_app_password() {
    let s = setup().await;
    let sam = owner(&s).await;
    let elsewhere = s.accounts.sign_in("sam", PASSWORD, &device()).await.unwrap();
    let other = s.accounts.session(elsewhere.token.expose()).await.unwrap().unwrap();
    s.accounts.sign_out_everywhere(&sam, sam.account).await.unwrap();
    let refused = s.accounts.make_app_password(&other, "Home Assistant").await;
    assert!(matches!(refused, Err(AccountsError::NotFound)), "{refused:?}");
    assert!(s.accounts.apps(&sam).await.unwrap().app_passwords.is_empty());
}

#[tokio::test]
async fn a_long_device_id_signing_in_again_still_replaces_its_sign_in() {
    let s = setup().await;
    let sam = owner(&s).await;
    let made = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    let app = AppDevice { device_id: "d".repeat(200), ..home_assistant() };
    for _ in 0..3 {
        s.accounts.jellyfin_sign_in("sam", made.password.expose(), &app, &device()).await.unwrap();
    }
    assert_eq!(s.accounts.apps(&sam).await.unwrap().jellyfin.len(), 1);
    let notices: Vec<uuid::Uuid> = sqlx::query_scalar(
        "SELECT profile FROM notification_events WHERE kind='security' AND detail LIKE '%Home Assistant%'",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(notices, [sam.profile]);
    // Another device whose long id begins alike is another device.
    let other = AppDevice { device_id: format!("{}e", "d".repeat(199)), ..home_assistant() };
    s.accounts.jellyfin_sign_in("sam", made.password.expose(), &other, &device()).await.unwrap();
    assert_eq!(s.accounts.apps(&sam).await.unwrap().jellyfin.len(), 2);
}

/// As Jellyfin compares them, and as the account's devices are listed.
#[tokio::test]
async fn devices_whose_ids_differ_only_in_case_keep_their_own_sign_ins() {
    let s = setup().await;
    let sam = owner(&s).await;
    let made = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    let mut tokens = Vec::new();
    for id in ["Kitchen", "kitchen", "kitchen"] {
        let app = AppDevice { device_id: id.into(), ..home_assistant() };
        tokens.push(s.accounts.jellyfin_sign_in("sam", made.password.expose(), &app, &device()).await.unwrap().token);
    }
    let mut good = Vec::new();
    for token in &tokens {
        good.push(s.accounts.jellyfin_token(token.expose()).await.unwrap().is_some());
    }
    assert_eq!(good, [true, false, true], "only the same id's earlier sign-in ends");

    // One removed, its next sign-in is news again, though the other stays.
    let notices = async || {
        let count = "SELECT COUNT(*) FROM notification_events WHERE kind='security' AND detail LIKE '%Home Assistant%'";
        sqlx::query_scalar::<_, i64>(count).fetch_one(s.db.read()).await.unwrap()
    };
    assert_eq!(notices().await, 2, "each new once");
    let mut tx = s.db.write().await.unwrap();
    s.accounts.end_jellyfin_device(&mut tx, sam.account, "Kitchen").await.unwrap();
    tx.commit().await.unwrap();
    let app = AppDevice { device_id: "Kitchen".into(), ..home_assistant() };
    s.accounts.jellyfin_sign_in("sam", made.password.expose(), &app, &device()).await.unwrap();
    assert_eq!(notices().await, 3);
}

#[tokio::test]
async fn an_app_sending_no_device_id_signing_in_again_replaces_its_sign_in() {
    let s = setup().await;
    let sam = owner(&s).await;
    let made = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    let app = AppDevice { device_id: String::new(), ..home_assistant() };
    for _ in 0..3 {
        s.accounts.jellyfin_sign_in("sam", made.password.expose(), &app, &device()).await.unwrap();
    }
    assert_eq!(s.accounts.apps(&sam).await.unwrap().jellyfin.len(), 1, "the same names from the same address");
    // Another app, or the same from elsewhere, is another device.
    let kodi = AppDevice { app: "Kodi".into(), ..app.clone() };
    s.accounts.jellyfin_sign_in("sam", made.password.expose(), &kodi, &device()).await.unwrap();
    let away = Device { address: Some("192.168.1.10".parse::<IpAddr>().unwrap()), ..device() };
    s.accounts.jellyfin_sign_in("sam", made.password.expose(), &app, &away).await.unwrap();
    assert_eq!(s.accounts.apps(&sam).await.unwrap().jellyfin.len(), 3);
}

/// Behind a named proxy that gives no address, every app is at `100::`
/// (remote.md#named-proxies): two installs sharing an app password and
/// names there are told apart by nothing, so neither replaces the other.
#[tokio::test]
async fn installs_with_no_address_known_keep_their_own_sign_ins() {
    let s = setup().await;
    let sam = owner(&s).await;
    let made = s.accounts.make_app_password(&sam, "Home Assistant").await.unwrap();
    let app = AppDevice { device_id: String::new(), ..home_assistant() };
    let unknown = Device { address: Some("100::".parse::<IpAddr>().unwrap()), ..device() };
    for _ in 0..2 {
        s.accounts.jellyfin_sign_in("sam", made.password.expose(), &app, &unknown).await.unwrap();
    }
    assert_eq!(s.accounts.apps(&sam).await.unwrap().jellyfin.len(), 2);
    // One that sends its DeviceId still replaces its own.
    let named = AppDevice { device_id: "kitchen".into(), ..home_assistant() };
    for _ in 0..2 {
        s.accounts.jellyfin_sign_in("sam", made.password.expose(), &named, &unknown).await.unwrap();
    }
    assert_eq!(s.accounts.apps(&sam).await.unwrap().jellyfin.len(), 3);
}

#[tokio::test]
async fn using_an_app_after_ninety_days_makes_it_familiar_again() {
    let s = setup().await;
    let sam = owner(&s).await;
    let app = home_assistant();
    let signed = s.accounts.jellyfin_sign_in("sam", PASSWORD, &app, &device()).await.unwrap();
    s.clock.advance(Duration::from_secs(91 * 86400));
    // Another sign-in clears old device records. The app token lasts 180 days.
    s.accounts.sign_in("sam", PASSWORD, &device()).await.unwrap();
    assert!(s.accounts.jellyfin_token(signed.token.expose()).await.unwrap().is_some());
    s.accounts.jellyfin_sign_in("sam", PASSWORD, &app, &device()).await.unwrap();
    let notices: Vec<uuid::Uuid> = sqlx::query_scalar(
        "SELECT profile FROM notification_events WHERE kind='security' AND detail LIKE '%Home Assistant%'",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(notices, [sam.profile]);
}

#[tokio::test]
async fn an_app_ended_in_apps_and_devices_is_new_again() {
    let s = setup().await;
    let sam = owner(&s).await;
    let app = home_assistant();
    let told = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM notification_events WHERE detail LIKE '%Home Assistant%'")
            .fetch_one(s.db.read())
            .await
            .unwrap()
    };
    let sign_in = |password: &str| {
        let (s, app, password) = (&s, &app, password.to_owned());
        async move { s.accounts.jellyfin_sign_in("sam", &password, app, &device()).await.unwrap() }
    };
    let signed = sign_in(PASSWORD).await;
    s.accounts.sign_out_jellyfin_token(signed.token.expose()).await.unwrap();
    let signed = sign_in(PASSWORD).await;
    assert_eq!(told().await, 1, "signing out keeps it known");
    s.accounts.end_jellyfin_app(&sam, signed.id).await.unwrap();
    s.accounts.sign_out_jellyfin_token(sign_in(PASSWORD).await.token.expose()).await.unwrap();
    assert_eq!(told().await, 2);
    let made = s.accounts.make_app_password(&sam, "Kitchen").await.unwrap();
    sign_in(made.password.expose()).await;
    assert_eq!(told().await, 2);
    s.accounts.end_app_password(&sam, made.app_password.id).await.unwrap();
    s.accounts.sign_out_jellyfin_token(sign_in(PASSWORD).await.token.expose()).await.unwrap();
    assert_eq!(told().await, 3);

    let kid = with_kid(&s, &sam).await;
    let theirs = s.accounts.make_app_password(&kid, "Tablet").await.unwrap();
    sign_in(theirs.password.expose()).await;
    assert_eq!(told().await, 3, "known to the account");
    s.accounts.delete_profile(&sam, kid.profile).await.unwrap();
    let signed = sign_in(PASSWORD).await;
    assert_eq!(told().await, 4, "deleting its profile ended it");

    // The app that changed the password stays signed in, and known.
    let new = "a whole new password";
    let viewer = s.accounts.jellyfin_token(signed.token.expose()).await.unwrap().unwrap();
    s.accounts.jellyfin_change_password(&viewer, PASSWORD, new, &device()).await.unwrap();
    s.accounts.sign_out_jellyfin_token(signed.token.expose()).await.unwrap();
    sign_in(new).await;
    assert_eq!(told().await, 4);
}
