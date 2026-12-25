//! The household as the other parts meet it: the limits' part gives new
//! profiles their limits and says whether a switch widens what's seen, and
//! a profile's data elsewhere goes with it.

#![allow(clippy::unwrap_used)]

use std::net::IpAddr;
use std::sync::{Arc, Mutex};

use accounts::household::{AccountChange, Languages, ProfileChange};
use accounts::invitations::NewInvitation;
use accounts::{
    Accounts, AccountsError, AgeLimit, Device, InvitationLimits, LimitsFuture, MovedPin, ProfileLimitsSink, Role,
    SessionViewer, ShowMode,
};
use context::{Context, ManualClock, SeededRandom};
use sqlx::SqliteConnection;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery";

/// What the accounts asked of the limits' part.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    Invitation(Uuid, InvitationLimits),
    Copy(Uuid, Uuid),
    /// A PIN removed such that the profile's offline limit goes with it.
    PinRemoved(Uuid),
}

#[derive(Default)]
struct Recorder {
    asked: Mutex<Vec<Asked>>,
    /// What `sees_more` answers.
    more: Mutex<bool>,
}

impl ProfileLimitsSink for Recorder {
    fn apply_invitation<'a>(
        &'a self,
        _: &'a mut SqliteConnection,
        profile: Uuid,
        limits: &'a InvitationLimits,
    ) -> LimitsFuture<'a, ()> {
        self.asked.lock().unwrap().push(Asked::Invitation(profile, limits.clone()));
        Box::pin(std::future::ready(Ok(())))
    }

    fn copy<'a>(&'a self, _: &'a mut SqliteConnection, from: Uuid, to: Uuid) -> LimitsFuture<'a, ()> {
        self.asked.lock().unwrap().push(Asked::Copy(from, to));
        Box::pin(std::future::ready(Ok(())))
    }

    fn sees_more<'a>(&'a self, _: Uuid, _: Uuid) -> LimitsFuture<'a, bool> {
        Box::pin(std::future::ready(Ok(*self.more.lock().unwrap())))
    }

    fn pin_removed<'a>(&'a self, _: &'a mut SqliteConnection, profile: Uuid) -> LimitsFuture<'a, ()> {
        self.asked.lock().unwrap().push(Asked::PinRemoved(profile));
        Box::pin(std::future::ready(Ok(())))
    }
}

struct Setup {
    _dir: tempfile::TempDir,
    db: db::Db,
    accounts: Accounts,
    limits: Arc<Recorder>,
}

async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_795_000_000)), Arc::new(SeededRandom::new(5)));
    let limits = Arc::new(Recorder::default());
    let accounts = Accounts::new(context, db.clone()).with_limits(limits.clone());
    Setup { _dir: dir, db, accounts, limits }
}

fn device() -> Device {
    Device {
        user_agent: "Firefox".into(),
        address: Some("192.168.1.2".parse::<IpAddr>().unwrap()),
        path_home: None,
        address_outside: true,
    }
}

async fn owner(s: &Setup) -> SessionViewer {
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let signed_in = s.accounts.setup(&code, "Sam", PASSWORD, None, &device()).await.unwrap();
    s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap()
}

#[tokio::test]
async fn wrong_invitation_codes_are_limited_by_network() {
    let s = setup().await;
    let sam = owner(&s).await;
    let (_, code) = s.accounts.make_invitation(&sam, member_like()).await.unwrap();
    let from = |address: &str| Device { address: Some(address.parse().unwrap()), ..device() };
    // A public IPv6 address's /64 is one network, however it rotates.
    for n in 0..5 {
        let wrong =
            s.accounts.invitation_preview("AAAA-AAAA-AAAA-AAAA", &from(&format!("2001:db8:7:8::{}", n + 1))).await;
        assert!(matches!(wrong, Err(AccountsError::NotFound)), "{wrong:?}");
    }
    let held = s.accounts.invitation_preview(code.expose(), &from("2001:db8:7:8::99")).await;
    assert!(matches!(held, Err(AccountsError::TooManyAttempts { .. })), "{held:?}");
    s.accounts.invitation_preview(code.expose(), &from("2001:db8:7:9::1")).await.expect("another network doesn't wait");
}

#[tokio::test]
async fn an_invitations_limits_become_the_new_main_profiles() {
    let s = setup().await;
    let sam = owner(&s).await;
    let limits = InvitationLimits {
        libraries: Some(vec![Uuid::from_u128(9)]),
        age_limit: Some(AgeLimit::Age { age: 12 }),
        labels_hidden: vec!["Scary".into()],
        labels_shown: vec!["School".into()],
        show_mode: ShowMode::AsWell,
    };
    let member =
        NewInvitation { note: String::new(), role: Role::Member, home: false, limits: limits.clone(), days: 7 };
    let (_, code) = s.accounts.make_invitation(&sam, member).await.unwrap();
    let joined = s
        .accounts
        .accept_invitation(
            code.expose(),
            "priya",
            PASSWORD,
            accounts::invitations::JoinProfile::default(),
            &device(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(*s.limits.asked.lock().unwrap(), [Asked::Invitation(joined.me.profile, limits.clone())]);

    // An administrator's invitation carries none, and none are given.
    let admin = NewInvitation { role: Role::Administrator, limits, ..member_like() };
    let (made, code) = s.accounts.make_invitation(&sam, admin).await.unwrap();
    assert_eq!(made.limits, InvitationLimits::default());
    s.accounts
        .accept_invitation(
            code.expose(),
            "alex",
            PASSWORD,
            accounts::invitations::JoinProfile::default(),
            &device(),
            None,
        )
        .await
        .unwrap();
    assert_eq!(s.limits.asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_change_of_the_household_is_told_once_saved() {
    let s = setup().await;
    let mut changes = s.accounts.home_changes();
    let sam = owner(&s).await;
    assert!(changes.has_changed().unwrap(), "the first account's main profile owns the server");
    changes.mark_unchanged();
    let admin = NewInvitation { role: Role::Administrator, ..member_like() };
    let (_, code) = s.accounts.make_invitation(&sam, admin).await.unwrap();
    let alex = s
        .accounts
        .accept_invitation(
            code.expose(),
            "alex",
            PASSWORD,
            accounts::invitations::JoinProfile::default(),
            &device(),
            None,
        )
        .await
        .unwrap();
    assert!(!changes.has_changed().unwrap(), "an administrator joining isn't one");
    let wrong = s.accounts.hand_over(&sam, alex.me.profile, "not the password", None, &device()).await;
    assert!(wrong.is_err());
    assert!(!changes.has_changed().unwrap(), "nor is a hand-over refused");
    // An account marked home, no longer, disabled, and gone.
    let home = |home| AccountChange { home: Some(home), ..AccountChange::default() };
    let disabled = AccountChange { disabled: Some(true), ..AccountChange::default() };
    let friend = s.accounts.make_account(&sam, "friend", PASSWORD, None).await.unwrap().id;
    assert!(!changes.has_changed().unwrap(), "a new account isn't home");
    assert!(!s.accounts.is_home(friend).await.unwrap());
    for (change, is_home) in [(home(true), true), (home(false), false), (home(true), true), (disabled, false)] {
        s.accounts.change_account(&sam, friend, change).await.unwrap();
        assert!(changes.has_changed().unwrap());
        assert_eq!(s.accounts.is_home(friend).await.unwrap(), is_home);
        changes.mark_unchanged();
    }
    s.accounts.delete_account(&sam, friend).await.unwrap();
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();
    // A profile deleted alone: what it cast stops.
    let kid = s.accounts.add_profile(&sam, sam.account, "Kid").await.unwrap();
    assert!(!changes.has_changed().unwrap());
    s.accounts.delete_profile(&sam, kid.id).await.unwrap();
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();
    // One who joins as home.
    let (_, code) = s.accounts.make_invitation(&sam, NewInvitation { home: true, ..member_like() }).await.unwrap();
    let profile = accounts::invitations::JoinProfile::default();
    let joined =
        s.accounts.accept_invitation(code.expose(), "robin", PASSWORD, profile, &device(), None).await.unwrap();
    assert!(changes.has_changed().unwrap());
    assert!(s.accounts.is_home(joined.me.account).await.unwrap());
    changes.mark_unchanged();
    s.accounts.hand_over(&sam, alex.me.profile, PASSWORD, None, &device()).await.unwrap();
    assert!(changes.has_changed().unwrap());
}

fn member_like() -> NewInvitation {
    NewInvitation { note: String::new(), role: Role::Member, home: false, limits: InvitationLimits::default(), days: 7 }
}

#[tokio::test]
async fn a_new_profile_starts_at_its_main_profiles_limits() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = s.accounts.add_profile(&sam, sam.account, "Kid").await.unwrap();
    assert_eq!(*s.limits.asked.lock().unwrap(), [Asked::Copy(sam.profile, kid.id)]);
}

#[tokio::test]
async fn a_pin_is_asked_only_when_the_profile_sees_more() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = s.accounts.add_profile(&sam, sam.account, "Kid").await.unwrap();
    let teen = s.accounts.add_profile(&sam, sam.account, "Teen").await.unwrap();
    s.accounts.set_pin(&sam, teen.id, "5678").await.unwrap();
    s.accounts.switch_profile(&sam, kid.id, None).await.unwrap();
    let as_kid = SessionViewer { profile: kid.id, role: Role::Member, main: false, confirmed: false, ..sam };

    *s.limits.more.lock().unwrap() = false;
    let picks = s.accounts.profiles_to_switch_to(&as_kid).await.unwrap();
    assert!(picks.iter().all(|(_, asks)| !asks), "Teen sees no more than Kid");
    s.accounts.switch_profile(&as_kid, teen.id, None).await.unwrap();

    *s.limits.more.lock().unwrap() = true;
    let refused = s.accounts.switch_profile(&as_kid, teen.id, None).await;
    assert!(matches!(refused, Err(AccountsError::PinNeeded)), "{refused:?}");

    // The main profile looks after the others: its PIN is always asked.
    *s.limits.more.lock().unwrap() = false;
    s.accounts.set_pin(&sam, sam.profile, "1234").await.unwrap();
    let refused = s.accounts.switch_profile(&as_kid, sam.profile, None).await;
    assert!(matches!(refused, Err(AccountsError::PinNeeded)), "{refused:?}");
}

#[tokio::test]
async fn only_the_main_profile_or_an_administrator_removing_a_pin_lifts_the_offline_limit() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = s.accounts.add_profile(&sam, sam.account, "Kid").await.unwrap();
    s.limits.asked.lock().unwrap().clear();
    let removed = || {
        s.limits.asked.lock().unwrap().iter().filter(|a| matches!(a, Asked::PinRemoved(_))).cloned().collect::<Vec<_>>()
    };

    // The kid removing its own keeps the limit its main profile set.
    s.accounts.set_pin(&sam, kid.id, "5678").await.unwrap();
    s.accounts.switch_profile(&sam, kid.id, Some("5678")).await.unwrap();
    let as_kid = SessionViewer { profile: kid.id, role: Role::Member, main: false, confirmed: false, ..sam };
    s.accounts.remove_pin(&as_kid, kid.id).await.unwrap();
    assert_eq!(removed(), []);

    // The main profile removing it lifts it, as removing its own does.
    s.accounts.set_pin(&sam, kid.id, "5678").await.unwrap();
    s.accounts.remove_pin(&sam, kid.id).await.unwrap();
    s.accounts.set_pin(&sam, sam.profile, "1234").await.unwrap();
    s.accounts.remove_pin(&sam, sam.profile).await.unwrap();
    assert_eq!(removed(), [Asked::PinRemoved(kid.id), Asked::PinRemoved(sam.profile)]);
}

#[tokio::test]
async fn a_hundred_wrong_pins_in_a_row_stop_it() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = s.accounts.add_profile(&sam, sam.account, "Kid").await.unwrap();
    s.accounts.set_pin(&sam, sam.profile, "1234").await.unwrap();
    let as_kid = SessionViewer { profile: kid.id, role: Role::Member, main: false, confirmed: false, ..sam };
    let mut conn = s.db.write().await.unwrap();
    sqlx::query("UPDATE profiles SET pin_wrong = 100 WHERE id = ?1")
        .bind(sam.profile)
        .execute(&mut *conn)
        .await
        .unwrap();
    conn.commit().await.unwrap();
    let locked = s.accounts.switch_profile(&as_kid, sam.profile, Some("1234")).await;
    assert!(matches!(locked, Err(AccountsError::PinLocked)), "{locked:?}");
    // From the main profile it's never asked; set again, it works.
    s.accounts.set_pin(&sam, sam.profile, "1234").await.unwrap();
    s.accounts.switch_profile(&as_kid, sam.profile, Some("1234")).await.unwrap();
}

#[tokio::test]
async fn a_profiles_data_goes_with_it() {
    let s = setup().await;
    let sam = owner(&s).await;
    let kid = s.accounts.add_profile(&sam, sam.account, "Kid").await.unwrap();
    let mut conn = s.db.write().await.unwrap();
    for insert in [
        "INSERT INTO profile_seq (profile_id, value) VALUES (?1, 1)",
        "INSERT INTO playback_qualities (profile_id, device_id, quality, chosen) VALUES (?1, x'00', 'auto', 1)",
        "INSERT INTO playlists (id, profile_id, title, created, seq) VALUES (x'01', ?1, 'Mine', 1, 1)",
    ] {
        sqlx::query(insert).bind(kid.id).execute(&mut *conn).await.unwrap();
    }
    conn.commit().await.unwrap();
    s.accounts.delete_profile(&sam, kid.id).await.unwrap();
    for count in [
        "SELECT COUNT(*) FROM profile_seq",
        "SELECT COUNT(*) FROM playback_qualities",
        "SELECT COUNT(*) FROM playlists",
    ] {
        let left: i64 = sqlx::query_scalar(count).fetch_one(s.db.read()).await.unwrap();
        assert_eq!(left, 0, "{count}");
    }
}

/// A Plex PIN brought by moving in (moving-in.md#people-and-limits) goes
/// only to a member's profile with no PIN of its own: never over one, nor
/// to an account's own sign-in or an administrator's profile.
#[tokio::test]
async fn a_moved_pin_goes_only_where_a_profile_has_none() {
    let s = setup().await;
    let sam = owner(&s).await;
    let hash = s.accounts.hash_pin("1234").await.unwrap();
    let other = s.accounts.hash_pin("5678").await.unwrap();

    let kid = s.accounts.add_moved_profile(Uuid::from_u128(11), sam.account, "Robin").await.unwrap();
    assert_eq!(s.accounts.give_moved_pin(kid.id, None).await.unwrap(), MovedPin::NotTyped);
    assert_eq!(s.accounts.give_moved_pin(kid.id, Some(&hash)).await.unwrap(), MovedPin::Kept);
    assert_eq!(s.accounts.give_moved_pin(kid.id, Some(&other)).await.unwrap(), MovedPin::HadOne);
    let kept: String = sqlx::query_scalar("SELECT pin_hash FROM profiles WHERE id = ?1")
        .bind(kid.id)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(kept, hash, "the first PIN stays");

    // The owner's own profile, and an administrator's.
    assert_eq!(s.accounts.give_moved_pin(sam.profile, Some(&hash)).await.unwrap(), MovedPin::NotThisProfile);
    let grown = s.accounts.add_moved_profile(Uuid::from_u128(12), sam.account, "Jo").await.unwrap();
    s.accounts.set_role(&sam, grown.id, Role::Administrator).await.unwrap();
    assert_eq!(s.accounts.give_moved_pin(grown.id, Some(&hash)).await.unwrap(), MovedPin::NotThisProfile);
    let pins: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM profiles WHERE pin_hash IS NOT NULL")
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(pins, 1, "only Robin's");
}

#[tokio::test]
async fn an_invitations_birthday_is_checked_against_the_servers_month() {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    // 2026-11-30T20:00:00Z: still November in UTC, December in Tokyo.
    let context = Context::new(Arc::new(ManualClock::at_unix_secs(1_796_068_800)), Arc::new(SeededRandom::new(5)));
    context.set_zone(context::Zone::named("Asia/Tokyo").unwrap());
    let accounts = Accounts::new(context, db.clone()).with_limits(Arc::new(Recorder::default()));
    let code = accounts.setup_code().await.unwrap().unwrap();
    let signed_in = accounts.setup(&code, "Sam", PASSWORD, None, &device()).await.unwrap();
    let sam = accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    // Born this December, as the server's month has it.
    let limits = InvitationLimits {
        age_limit: Some(AgeLimit::Birthday { month: 12, year: 2026 }),
        ..InvitationLimits::default()
    };
    let member = NewInvitation { limits, ..member_like() };
    accounts.make_invitation(&sam, member).await.unwrap();
}

#[tokio::test]
async fn a_profiles_languages_are_read_by_it_and_by_its_sessions() {
    let s = setup().await;
    let code = s.accounts.setup_code().await.unwrap().unwrap();
    let signed_in = s.accounts.setup(&code, "Sam", PASSWORD, None, &device()).await.unwrap();
    let token = signed_in.token.expose();
    let sam = s.accounts.session(token).await.unwrap().unwrap();
    // A new profile chose neither: the server's, then the browser's.
    assert_eq!(s.accounts.languages(sam.profile).await.unwrap(), Some(Languages::default()));
    let change = ProfileChange {
        language: Some(Some("nl".into())),
        interface_language: Some(Some("de".into())),
        ..ProfileChange::default()
    };
    let changed = s.accounts.change_profile(&sam, sam.profile, change).await.unwrap();
    assert_eq!(changed.interface_language.as_deref(), Some("de"));
    let kept = Some(Languages { own: Some("nl".into()), interface: Some("de".into()) });
    assert_eq!(s.accounts.languages(sam.profile).await.unwrap(), kept);
    assert_eq!(s.accounts.session_languages(token).await.unwrap(), kept);
    assert_eq!(s.accounts.session_languages("not a token").await.unwrap(), None);
    assert_eq!(s.accounts.languages(Uuid::from_u128(9)).await.unwrap(), None);
    // Not a language tag: refused, naming the field.
    let wrong = ProfileChange { interface_language: Some(Some("x".into())), ..ProfileChange::default() };
    let refused = s.accounts.change_profile(&sam, sam.profile, wrong).await;
    assert!(matches!(refused, Err(AccountsError::Invalid { field: "interface_language", .. })), "{refused:?}");
    let cleared = ProfileChange { interface_language: Some(None), ..ProfileChange::default() };
    assert_eq!(s.accounts.change_profile(&sam, sam.profile, cleared).await.unwrap().interface_language, None);
}

#[tokio::test]
async fn email_prefill_is_bound_to_the_waiting_invitation_and_does_not_verify_an_account() {
    let s = setup().await;
    let sam = owner(&s).await;
    let accounts = &s.accounts;
    let recipient = Some("first@example.com");
    let (one, code) = accounts.make_invitation_to(&sam, member_like(), recipient).await.unwrap();
    let (two, other) = accounts.make_invitation_to(&sam, member_like(), recipient).await.unwrap();
    let code = code.expose();
    assert_ne!(one.number, two.number);
    assert!(accounts.begin_delivery(&sam, one.id, other.expose()).await.is_err());
    let (_, token) = accounts.begin_delivery(&sam, one.id, code).await.unwrap();
    assert!(accounts.begin_delivery(&sam, one.id, code).await.is_err());
    assert_eq!(accounts.invitation_recipient(code, &token, &device()).await.unwrap().as_deref(), recipient);
    assert_eq!(accounts.invitation_recipient(other.expose(), &token, &device()).await.unwrap(), None);
    assert_eq!(accounts.invitation_recipient(code, "wrong", &device()).await.unwrap(), None);
    accounts.finish_delivery(one.id, "failed").await.unwrap();
    let (again, _) = accounts.begin_delivery(&sam, one.id, code).await.unwrap();
    assert_eq!(one.expires, again.expires);
    accounts.finish_delivery(one.id, "sent").await.unwrap();
    assert!(accounts.begin_delivery(&sam, one.id, code).await.is_err());
    let email = Some("different@example.com");
    let profile = accounts::invitations::JoinProfile { name: None, email };
    let done = accounts.accept_invitation(code, "river", PASSWORD, profile, &device(), None).await.unwrap();
    let viewer = accounts.session(done.token.expose()).await.unwrap().unwrap();
    let saved = accounts.email(&viewer).await.unwrap();
    assert_eq!(saved.pending.as_deref(), email);
    assert!(saved.verified.is_none());
    accounts.withdraw_invitation(&sam, two.id).await.unwrap();
    let left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM invitations WHERE recipient IS NOT NULL OR prefill_hash IS NOT NULL")
            .fetch_one(s.db.read())
            .await
            .unwrap();
    assert_eq!(left, 0);
}
