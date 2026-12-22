//! Two-step sign-in (accounts.md#two-step-sign-in): turning it on, the
//! second step and its limits, recovery codes, requiring it of everyone,
//! an administrator turning it off; and password sign-in turned off while
//! single sign-on is on (accounts.md#password-sign-in). Nothing signs in on
//! a password alone where a second step is due: not the web client, not
//! the Jellyfin-compatible API, not a provider without its own.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, UNIX_EPOCH};

use accounts::AppDevice;
use accounts::household::AccountChange;
use accounts::invitations::NewInvitation;
use accounts::passkeys::Given;
use accounts::sso::{Finished, ProviderChange, Start, VerifiedIdentity};
use accounts::two_step::{CodeRefused, SignInSettingsChange, Way, base32_decode, code_at};
use accounts::{AccountsError, Clash, Ended, Forbid, InvitationLimits, Role, SessionViewer};
use context::Clock;

use crate::sso::{PASSWORD, Setup, device, identity, setup};

/// An authenticator app: the secret it was given.
struct App(Vec<u8>);

impl App {
    /// Its code now, by the test's clock.
    fn code(&self, s: &Setup) -> String {
        let now = s.clock.now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        code_at(&self.0, i64::try_from(now).unwrap())
    }
}

/// Turns two-step on for the account `viewer` is signed in to, in a session
/// that signed in just now: the app, and the recovery codes.
async fn turn_on(s: &Setup, viewer: &SessionViewer) -> (App, Vec<String>) {
    let new = s.accounts.begin_app(viewer, None, None, &device()).await.unwrap();
    assert!(new.uri.starts_with("otpauth://totp/"), "{}", new.uri);
    let app = App(base32_decode(&new.secret).unwrap());
    let codes = s.accounts.finish_app(viewer, &app.code(s), None, &device()).await.unwrap().expect("turned on");
    (app, codes)
}

fn due(result: Result<accounts::SignedIn, AccountsError>) -> accounts::two_step::SecondStepDue {
    match result {
        Err(AccountsError::TwoStepDue(due)) => *due,
        other => panic!("no second step asked: {other:?}"),
    }
}

/// Moves on past the code's 30 seconds, so the next one is new.
fn next_code(s: &Setup) {
    s.clock.advance(Duration::from_secs(30));
}

/// A member, "jo" (Jo Lee to the household), signed in with the password
/// just now, and the session's token.
async fn jo(s: &Setup) -> (SessionViewer, String) {
    s.accounts.make_account(&s.owner, "jo", PASSWORD, Some("Jo Lee")).await.unwrap();
    let signed_in = s.accounts.sign_in("jo", PASSWORD, &device()).await.unwrap();
    let token = signed_in.token.expose().to_owned();
    let jo = s.accounts.session(&token).await.unwrap().unwrap();
    // Made with a password the administrator chose: chosen again first.
    s.accounts.change_password(&jo, PASSWORD, None, JOS, false, &device()).await.unwrap();
    (s.accounts.session(&token).await.unwrap().unwrap(), token)
}

/// Links `jo` through the provider as `sub-jo`.
async fn link(s: &Setup, jo: &SessionViewer, token: &str) {
    let (finished, _) = s.through(Start::Link { viewer: jo }, Ok(identity("sub-jo", "jo", &[])), Some(token)).await;
    assert!(matches!(finished, Finished::Linked { .. }), "{finished:?}");
}

const JOS: &str = "jo's own long password";

#[tokio::test]
async fn a_password_alone_no_longer_signs_in_once_two_step_is_on() {
    let s = setup().await;
    let (app, codes) = turn_on(&s, &s.owner).await;
    assert_eq!(codes.len(), 10);
    assert!(s.accounts.has_second_step(s.owner.account).await.unwrap());
    let view = s.accounts.own_two_step(&s.owner).await.unwrap();
    assert!(view.on && !view.stopped && view.app_added.is_some());
    assert_eq!(view.recovery_codes_left, 10);

    let due = due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    assert_eq!(due.asked.ways, vec![Way::App, Way::Recovery]);
    assert!(!due.asked.stopped);
    let ticket = due.ticket.expose();
    let wrong = s.accounts.second_step(ticket, "000000").await.unwrap_err();
    assert!(matches!(wrong, AccountsError::CodeRefused(CodeRefused::Wrong)), "{wrong:?}");
    // The code that turned it on was used: it waits for the next one.
    let used = s.accounts.second_step(ticket, &app.code(&s)).await.unwrap_err();
    assert!(matches!(used, AccountsError::CodeRefused(CodeRefused::Used)), "{used:?}");
    next_code(&s);
    let taken = s.accounts.second_step(ticket, &app.code(&s)).await.unwrap();
    assert_eq!(taken.signed_in.me.account, s.owner.account);
    assert_eq!(taken.taken.recovery_codes_left, None);
    let viewer = s.accounts.session(taken.signed_in.token.expose()).await.unwrap().unwrap();
    assert!(viewer.confirmed, "two steps confirm as the password did");
    let again = s.accounts.second_step(ticket, &app.code(&s)).await.unwrap_err();
    assert!(matches!(again, AccountsError::SecondStepGone), "a ticket works once: {again:?}");

    // A recovery code, however it's typed, once.
    let due = self::due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    let typed = codes[0].to_uppercase().replace('-', " ");
    let taken = s.accounts.second_step(due.ticket.expose(), &typed).await.unwrap();
    assert_eq!(taken.taken.recovery_codes_left, Some(9));
    let due = self::due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    let used = s.accounts.second_step(due.ticket.expose(), &codes[0]).await.unwrap_err();
    assert!(matches!(used, AccountsError::CodeRefused(CodeRefused::Wrong)), "{used:?}");
}

#[tokio::test]
async fn a_sign_in_waits_ten_minutes_for_its_second_step() {
    let s = setup().await;
    let (app, _) = turn_on(&s, &s.owner).await;
    let due = due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    assert_eq!(s.accounts.second_step_asked(due.ticket.expose()).await.unwrap(), due.asked);
    s.clock.advance(Duration::from_secs(10 * 60));
    let gone = s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await.unwrap_err();
    assert!(matches!(gone, AccountsError::SecondStepGone), "{gone:?}");
    assert!(matches!(s.accounts.second_step("not a ticket", "123456").await, Err(AccountsError::SecondStepGone)));
}

#[tokio::test]
async fn five_wrong_codes_lock_the_accounts_codes_for_a_while() {
    let s = setup().await;
    let (app, codes) = turn_on(&s, &s.owner).await;
    let due = due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    let ticket = due.ticket.expose();
    for _ in 0..5 {
        assert!(matches!(s.accounts.second_step(ticket, "111111").await, Err(AccountsError::CodeRefused(_))));
    }
    let notices: Vec<uuid::Uuid> = sqlx::query_scalar(
        "SELECT profile FROM notification_events WHERE kind='security' AND detail='account_attacked'",
    )
    .fetch_all(s.db.read())
    .await
    .unwrap();
    assert_eq!(notices, [s.owner.profile]);
    next_code(&s);
    let locked = s.accounts.second_step(ticket, &app.code(&s)).await.unwrap_err();
    assert!(matches!(locked, AccountsError::CodesLocked { .. }), "even the right code waits: {locked:?}");
    let locked = s.accounts.second_step(ticket, &codes[1]).await.unwrap_err();
    assert!(matches!(locked, AccountsError::CodesLocked { .. }), "a recovery code too: {locked:?}");
    // Confirming, which asks for a code too, is locked with it.
    let confirm =
        s.accounts.confirm(&s.owner, PASSWORD, Some(Given::Code(&app.code(&s))), &device(), false).await.unwrap_err();
    assert!(matches!(confirm, AccountsError::CodesLocked { .. }), "{confirm:?}");

    s.clock.advance(Duration::from_secs(15 * 60));
    let due = self::due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await.unwrap();
}

#[tokio::test]
async fn after_a_hundred_wrong_codes_in_a_row_only_a_recovery_code_works() {
    let s = setup().await;
    let (app, codes) = turn_on(&s, &s.owner).await;
    for _ in 0..20 {
        let due = due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
        for _ in 0..5 {
            let _ = s.accounts.second_step(due.ticket.expose(), "222222").await;
        }
        s.clock.advance(Duration::from_secs(15 * 60));
    }
    let due = due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    assert_eq!(due.asked.ways, vec![Way::Recovery], "the app's codes stopped");
    assert!(due.asked.stopped);
    let stopped = s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await.unwrap_err();
    assert!(matches!(stopped, AccountsError::CodeRefused(CodeRefused::Stopped)), "{stopped:?}");
    let taken = s.accounts.second_step(due.ticket.expose(), &codes[0]).await.unwrap();
    assert!(taken.taken.stopped, "it says someone may know the password");
    let viewer = s.accounts.session(taken.signed_in.token.expose()).await.unwrap().unwrap();
    assert!(s.accounts.own_two_step(&viewer).await.unwrap().stopped, "until the app is set up again");

    // Moving to an app again takes the password and a recovery code.
    let needed = s.accounts.begin_app(&viewer, Some(PASSWORD), None, &device()).await.unwrap_err();
    assert!(matches!(needed, AccountsError::CodeRefused(CodeRefused::Needed(_))), "{needed:?}");
    let new = s.accounts.begin_app(&viewer, Some(PASSWORD), Some(Given::Code(&codes[1])), &device()).await.unwrap();
    let new_app = App(base32_decode(&new.secret).unwrap());
    let moved = s.accounts.finish_app(&viewer, &new_app.code(&s), None, &device()).await.unwrap();
    assert_eq!(moved, None, "moved: the recovery codes stay");
    assert!(!s.accounts.own_two_step(&viewer).await.unwrap().stopped);
    next_code(&s);
    let due = self::due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    let old = s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await;
    assert!(old.is_err() || app.code(&s) == new_app.code(&s), "the old app's codes stop");
    s.accounts.second_step(due.ticket.expose(), &new_app.code(&s)).await.unwrap();
}

#[tokio::test]
async fn turning_it_on_asks_for_the_password_unless_just_signed_in() {
    let s = setup().await;
    // An hour after signing in, the password is asked with the first code.
    s.clock.advance(Duration::from_secs(60 * 60));
    let new = s.accounts.begin_app(&s.owner, None, None, &device()).await.unwrap();
    let app = App(base32_decode(&new.secret).unwrap());
    let wrong = s.accounts.finish_app(&s.owner, &app.code(&s), Some("not it"), &device()).await.unwrap_err();
    assert!(matches!(wrong, AccountsError::WrongPassword), "{wrong:?}");
    let wrong = s.accounts.finish_app(&s.owner, "000000", Some(PASSWORD), &device()).await.unwrap_err();
    assert!(matches!(wrong, AccountsError::CodeRefused(CodeRefused::Wrong)), "{wrong:?}");
    assert!(new.password_needed);
    let left_out = s.accounts.finish_app(&s.owner, &app.code(&s), None, &device()).await.unwrap_err();
    assert!(
        matches!(left_out, AccountsError::Invalid { field: "password", .. }),
        "asked for, not counted as wrong: {left_out:?}"
    );
    let codes = s.accounts.finish_app(&s.owner, &app.code(&s), Some(PASSWORD), &device()).await.unwrap();
    assert_eq!(codes.map(|c| c.len()), Some(10));
    let gone = s.accounts.finish_app(&s.owner, &app.code(&s), None, &device()).await.unwrap_err();
    assert!(matches!(gone, AccountsError::Conflict(Clash::SetupGone)), "taken once: {gone:?}");
}

#[tokio::test]
async fn confirming_changing_the_password_and_handing_over_take_the_second_step() {
    let s = setup().await;
    let (app, codes) = turn_on(&s, &s.owner).await;
    next_code(&s);
    let needed = s.accounts.confirm(&s.owner, PASSWORD, None, &device(), false).await.unwrap_err();
    assert!(matches!(needed, AccountsError::CodeRefused(CodeRefused::Needed(_))), "{needed:?}");
    s.accounts.confirm(&s.owner, PASSWORD, Some(Given::Code(&app.code(&s))), &device(), false).await.unwrap();

    let needed = s.accounts.change_password(&s.owner, PASSWORD, None, "another long password", false, &device()).await;
    assert!(matches!(needed, Err(AccountsError::CodeRefused(CodeRefused::Needed(_)))), "{needed:?}");

    let (jo, _) = jo(&s).await;
    s.accounts.set_role(&s.owner, jo.profile, Role::Administrator).await.unwrap();
    let needed = s.accounts.hand_over(&s.owner, jo.profile, PASSWORD, None, &device()).await;
    assert!(matches!(needed, Err(AccountsError::CodeRefused(CodeRefused::Needed(_)))), "{needed:?}");
    s.accounts.hand_over(&s.owner, jo.profile, PASSWORD, Some(Given::Code(&codes[0])), &device()).await.unwrap();
}

#[tokio::test]
async fn recovery_codes_are_made_again_and_two_step_turned_off_with_a_second_step() {
    let s = setup().await;
    let (app, codes) = turn_on(&s, &s.owner).await;
    let fresh =
        s.accounts.new_recovery_codes(&s.owner, PASSWORD, Some(Given::Code(&codes[0])), &device()).await.unwrap();
    assert_eq!(fresh.len(), 10);
    let due = due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    let old = s.accounts.second_step(due.ticket.expose(), &codes[1]).await.unwrap_err();
    assert!(matches!(old, AccountsError::CodeRefused(CodeRefused::Wrong)), "the old ones stop: {old:?}");

    let wrong =
        s.accounts.turn_off_two_step(&s.owner, "not it", Some(Given::Code(&fresh[0])), &device()).await.unwrap_err();
    assert!(matches!(wrong, AccountsError::WrongPassword), "{wrong:?}");
    let waiting = self::due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    next_code(&s);
    s.accounts.turn_off_two_step(&s.owner, PASSWORD, Some(Given::Code(&app.code(&s))), &device()).await.unwrap();
    assert!(!s.accounts.has_second_step(s.owner.account).await.unwrap());
    let gone = s.accounts.second_step(waiting.ticket.expose(), "000000").await.unwrap_err();
    assert!(matches!(gone, AccountsError::SecondStepGone), "it starts again: {gone:?}");
    s.accounts.sign_in("owner", PASSWORD, &device()).await.unwrap();
}

#[tokio::test]
async fn requiring_two_step_signs_out_everyone_without_one_who_sets_it_up_next() {
    let s = setup().await;
    let (_, jo_token) = jo(&s).await;
    let jo_session = s.accounts.sign_in("jo", JOS, &device()).await.unwrap();
    let require = SignInSettingsChange { two_step_required: Some(true), ..SignInSettingsChange::default() };
    let refused = s.accounts.change_sign_in_settings(&s.owner, require.clone()).await.unwrap_err();
    assert!(matches!(refused, AccountsError::Forbidden(Forbid::NoSecondStep)), "{refused:?}");

    turn_on(&s, &s.owner).await;
    let before = s.accounts.sign_in_settings(&s.owner).await.unwrap();
    let names = before.without_second_step.iter().map(|a| a.name.as_str()).collect::<Vec<_>>();
    assert_eq!(names, ["Jo Lee"], "as the household knows them, not their sign-in names");
    let jo_id = before.without_second_step[0].id;
    assert!(!s.accounts.account(&s.owner, jo_id).await.unwrap().two_step_required);
    let settings = s.accounts.change_sign_in_settings(&s.owner, require.clone()).await.unwrap();
    assert!(settings.two_step_required);
    assert!(s.accounts.account(&s.owner, jo_id).await.unwrap().two_step_required, "its account says so");
    assert!(s.accounts.session(jo_session.token.expose()).await.unwrap().is_none(), "signed out everywhere");
    assert_eq!(s.accounts.ended_why(jo_session.token.expose()).await.unwrap(), Some(Ended::TwoStepRequired));
    assert!(s.accounts.session(&jo_token).await.unwrap().is_none());
    assert!(!s.accounts.sessions(&s.owner, s.owner.account).await.unwrap().is_empty(), "the owner's stay");

    // Jo's next sign-in sets it up before anything else, with no password
    // asked again.
    let signed_in = s.accounts.sign_in("jo", JOS, &device()).await.unwrap();
    assert!(signed_in.me.two_step_setup_needed);
    let jo = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    assert!(jo.two_step_setup_needed);
    s.clock.advance(Duration::from_secs(60 * 60));
    let new = s.accounts.begin_app(&jo, None, None, &device()).await.unwrap();
    let app = App(base32_decode(&new.secret).unwrap());
    s.accounts.finish_app(&jo, &app.code(&s), None, &device()).await.unwrap().unwrap();
    assert!(!s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap().two_step_setup_needed);
    let off = s.accounts.turn_off_two_step(&jo, JOS, Some(Given::Code(&app.code(&s))), &device()).await.unwrap_err();
    assert!(matches!(off, AccountsError::Conflict(Clash::TwoStepRequired)), "{off:?}");
    // The Jellyfin-compatible API's password sign-in sends apps to Quick
    // Connect.
    let jellyfin = s.accounts.jellyfin_sign_in("jo", JOS, &app_device(), &device()).await.unwrap_err();
    assert!(matches!(jellyfin, AccountsError::Forbidden(Forbid::UseQuickConnect)), "{jellyfin:?}");
}

fn app_device() -> AppDevice {
    AppDevice { app: "Kodi".into(), device: "Living room".into(), device_id: "kodi-1".into(), version: "21".into() }
}

#[tokio::test]
async fn the_jellyfin_api_takes_app_passwords_but_not_a_password_alone() {
    let s = setup().await;
    let (jo, _) = jo(&s).await;
    let made = s.accounts.make_app_password(&jo, "Kodi").await.unwrap();
    s.accounts.jellyfin_sign_in("jo", JOS, &app_device(), &device()).await.unwrap();
    turn_on(&s, &jo).await;
    let refused = s.accounts.jellyfin_sign_in("jo", JOS, &app_device(), &device()).await.unwrap_err();
    assert!(matches!(refused, AccountsError::Forbidden(Forbid::UseQuickConnect)), "{refused:?}");
    let wrong = s.accounts.jellyfin_sign_in("jo", "not it", &app_device(), &device()).await.unwrap_err();
    assert!(matches!(wrong, AccountsError::WrongNameOrPassword), "a wrong one says nothing more: {wrong:?}");
    s.accounts.jellyfin_sign_in("jo", made.password.expose(), &app_device(), &device()).await.unwrap();
}

#[tokio::test]
async fn an_administrator_turns_someones_two_step_off_and_signs_them_out() {
    let s = setup().await;
    let (jo, _) = jo(&s).await;
    let (_, codes) = turn_on(&s, &jo).await;
    let first = due(s.accounts.sign_in("jo", JOS, &device()).await);
    let signed_in = s.accounts.second_step(first.ticket.expose(), &codes[0]).await.unwrap();
    let waiting = due(s.accounts.sign_in("jo", JOS, &device()).await);
    let yourself = s.accounts.turn_off_two_step_for(&s.owner, s.owner.account, false).await.unwrap_err();
    assert!(matches!(yourself, AccountsError::Forbidden(Forbid::Yourself)), "{yourself:?}");
    s.accounts.turn_off_two_step_for(&s.owner, jo.account, false).await.unwrap();
    assert!(s.accounts.session(signed_in.signed_in.token.expose()).await.unwrap().is_none(), "signed out everywhere");
    assert!(!s.accounts.has_second_step(jo.account).await.unwrap());
    assert!(!s.accounts.account(&s.owner, jo.account).await.unwrap().two_step);
    let gone = s.accounts.second_step(waiting.ticket.expose(), "000000").await.unwrap_err();
    assert!(matches!(gone, AccountsError::SecondStepGone), "a sign-in waiting meanwhile starts again: {gone:?}");
    s.accounts.sign_in("jo", JOS, &device()).await.unwrap();
    let again = s.accounts.turn_off_two_step_for(&s.owner, jo.account, false).await.unwrap_err();
    assert!(matches!(again, AccountsError::Conflict(Clash::TwoStepOff)), "{again:?}");
}

#[tokio::test]
async fn a_provider_without_its_own_second_step_waits_for_bosh_s() {
    let s = setup().await;
    let (jo, token) = jo(&s).await;
    link(&s, &jo, &token).await;
    let (app, _) = turn_on(&s, &jo).await;

    match s.sign_in(identity("sub-jo", "jo", &[])).await {
        Finished::SecondStep { due, .. } => {
            next_code(&s);
            let taken = s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await.unwrap();
            assert_eq!(taken.signed_in.me.account, jo.account);
        }
        other => panic!("signed in on the provider alone: {other:?}"),
    }
    let with_its_own = VerifiedIdentity { second_factor: true, ..identity("sub-jo", "jo", &[]) };
    assert!(matches!(s.sign_in(with_its_own).await, Finished::SignedIn { .. }), "its own second step counts");
}

#[tokio::test]
async fn a_providers_session_gives_the_password_to_turn_two_step_on() {
    let s = setup().await;
    let (jo, token) = jo(&s).await;
    link(&s, &jo, &token).await;
    let signed_in = match s.sign_in(identity("sub-jo", "jo", &[])).await {
        Finished::SignedIn { signed_in, .. } => signed_in,
        other => panic!("{other:?}"),
    };
    let through = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    let new = s.accounts.begin_app(&through, None, None, &device()).await.unwrap();
    assert!(new.password_needed, "signed in just now, but not with the password");
    let app = App(base32_decode(&new.secret).unwrap());
    let left_out = s.accounts.finish_app(&through, &app.code(&s), None, &device()).await.unwrap_err();
    assert!(matches!(left_out, AccountsError::Invalid { field: "password", .. }), "{left_out:?}");
    let codes = s.accounts.finish_app(&through, &app.code(&s), Some(JOS), &device()).await.unwrap();
    assert!(codes.is_some());
}

#[tokio::test]
async fn password_sign_in_goes_off_only_with_the_provider_on_and_nobody_left_with_only_a_password() {
    let s = setup().await;
    let (jo, token) = jo(&s).await;
    let off = SignInSettingsChange { password_sign_in: Some(false), ..SignInSettingsChange::default() };
    let refused = s.accounts.change_sign_in_settings(&s.owner, off.clone()).await.unwrap_err();
    match refused {
        AccountsError::PasswordOnly(accounts) => {
            assert_eq!(accounts.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Jo Lee"], "never the owner")
        }
        other => panic!("{other:?}"),
    }

    // Jo links through the provider.
    link(&s, &jo, &token).await;

    // An administrator who isn't the owner can't.
    let admin = SessionViewer { role: Role::Administrator, ..s.owner };
    let not_owner = s.accounts.change_sign_in_settings(&admin, off.clone()).await;
    assert!(matches!(not_owner, Err(AccountsError::Forbidden(Forbid::OwnerOnly))), "{not_owner:?}");
    let jo_app_password = s.accounts.make_app_password(&jo, "Kodi").await.unwrap();
    // A disabled account signs in no way: it doesn't keep passwords on.
    let sam = s.accounts.make_account(&s.owner, "sam", PASSWORD, None).await.unwrap();
    let disable = |disabled| AccountChange { disabled: Some(disabled), ..AccountChange::default() };
    s.accounts.change_account(&s.owner, sam.id, disable(true)).await.unwrap();
    let settings = s.accounts.change_sign_in_settings(&s.owner, off.clone()).await.unwrap();
    assert!(!settings.password_sign_in);
    assert!(!s.accounts.password_sign_in().await.unwrap());

    // Away from home, no password signs in; at home, the owner's alone.
    let away = s.accounts.sign_in("owner", PASSWORD, &device()).await.unwrap_err();
    assert!(matches!(away, AccountsError::Forbidden(Forbid::PasswordSignInOff)), "{away:?}");
    s.accounts.sign_in_from("owner", PASSWORD, &device(), true).await.unwrap();
    let member = s.accounts.sign_in_from("jo", JOS, &device(), true).await.unwrap_err();
    assert!(matches!(member, AccountsError::Forbidden(Forbid::PasswordSignInOff)), "{member:?}");
    let wrong = s.accounts.sign_in_from("jo", "not it", &device(), true).await.unwrap_err();
    assert!(matches!(wrong, AccountsError::WrongNameOrPassword), "a wrong one is wrong: {wrong:?}");
    // Confirming takes the owner's password at home, nobody else's.
    let away = s.accounts.confirm(&s.owner, PASSWORD, None, &device(), false).await;
    assert!(matches!(away, Err(AccountsError::Forbidden(Forbid::PasswordSignInOff))), "{away:?}");
    s.accounts.confirm(&s.owner, PASSWORD, None, &device(), true).await.unwrap();

    // Apps: the password is refused, an app password still works.
    let refused = s.accounts.jellyfin_sign_in("jo", JOS, &app_device(), &device()).await.unwrap_err();
    assert!(matches!(refused, AccountsError::Forbidden(Forbid::PasswordSignInOff)), "{refused:?}");
    // A wrong one the same: nothing tells an app which was right, and
    // nothing is counted, as no password was checked.
    for _ in 0..10 {
        let wrong = s.accounts.jellyfin_sign_in("jo", "not it", &app_device(), &device()).await.unwrap_err();
        assert!(matches!(wrong, AccountsError::Forbidden(Forbid::PasswordSignInOff)), "{wrong:?}");
    }
    s.accounts.jellyfin_sign_in("jo", jo_app_password.password.expose(), &app_device(), &device()).await.unwrap();

    // Invitations join through the provider alone; accounts aren't made
    // with a password.
    let new = NewInvitation {
        note: String::new(),
        role: Role::Member,
        home: false,
        limits: InvitationLimits::default(),
        days: 7,
    };
    let (_, code) = s.accounts.make_invitation(&s.owner, new).await.unwrap();
    let joined = s
        .accounts
        .accept_invitation(
            code.expose(),
            "kim",
            PASSWORD,
            accounts::invitations::JoinProfile::default(),
            &device(),
            None,
        )
        .await;
    assert!(matches!(joined, Err(AccountsError::Forbidden(Forbid::PasswordSignInOff))), "{joined:?}");
    let made = s.accounts.make_account(&s.owner, "lee", PASSWORD, None).await;
    assert!(matches!(made, Err(AccountsError::Forbidden(Forbid::PasswordSignInOff))), "{made:?}");

    // Jo can't unlink the provider: it's the only way in now.
    assert!(!s.accounts.own_sign_in(&jo).await.unwrap().links[0].can_unlink);
    let unlink = s.accounts.unlink(&jo, jo.account, s.provider, false).await;
    assert!(matches!(unlink, Err(AccountsError::Conflict(Clash::OnlyWayInWhileOff))), "{unlink:?}");
    // Sam enabled again signs in only with a password: passwords sign in
    // again, Jo's too, and Jo could unlink.
    s.accounts.change_account(&s.owner, sam.id, disable(false)).await.unwrap();
    assert!(s.accounts.password_sign_in().await.unwrap());
    assert!(s.accounts.own_sign_in(&jo).await.unwrap().links[0].can_unlink);
    s.accounts.change_account(&s.owner, sam.id, disable(true)).await.unwrap();
    assert!(!s.accounts.password_sign_in().await.unwrap(), "what was stored holds again");

    // Turning the provider off turns password sign-in back on.
    let change = ProviderChange { enabled: Some(false), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, s.provider, change).await.unwrap();
    assert!(s.accounts.password_sign_in().await.unwrap());
    let change = ProviderChange { enabled: Some(true), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, s.provider, change).await.unwrap();
    assert!(s.accounts.password_sign_in().await.unwrap(), "and it stays on");
    s.accounts.sign_in("jo", JOS, &device()).await.unwrap();
}

#[tokio::test]
async fn password_sign_in_stays_on_while_the_provider_is_off() {
    let s = setup().await;
    let change = ProviderChange { enabled: Some(false), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, s.provider, change).await.unwrap();
    let off = SignInSettingsChange { password_sign_in: Some(false), ..SignInSettingsChange::default() };
    let refused = s.accounts.change_sign_in_settings(&s.owner, off.clone()).await.unwrap_err();
    assert!(matches!(refused, AccountsError::Conflict(Clash::ProviderOff)), "{refused:?}");
}

#[tokio::test]
async fn a_providers_sign_in_goes_on_where_it_was_going_after_the_second_step() {
    let s = setup().await;
    let (jo, token) = jo(&s).await;
    link(&s, &jo, &token).await;
    let (app, _) = turn_on(&s, &jo).await;

    let here = device();
    let start = Start::SignIn { device: &here };
    let started = s.accounts.sso_start(s.provider, start, Some("/library/films"), false).await.unwrap();
    *s.fake.next.lock().unwrap() = Some(Ok(identity("sub-jo", "jo", &[])));
    let state = started.address.split("state=").nth(1).unwrap().to_owned();
    let callback = accounts::sso::Callback { params: vec![("state".into(), state), ("code".into(), "c".into())] };
    let binding = accounts::sso::Binding { secure: Some(&started.binding), plain: None };
    let answered = s.accounts.sso_finish(&callback, binding, None, &device()).await.unwrap();
    let Finished::SecondStep { due: waits, .. } = answered.finished else { panic!("{:?}", answered.finished) };
    next_code(&s);
    let taken = s.accounts.second_step(waits.ticket.expose(), &app.code(&s)).await.unwrap();
    assert_eq!(taken.return_to.as_deref(), Some("/library/films"), "kept with the ticket");

    // A password's sign-in has nowhere it was going.
    let due = due(s.accounts.sign_in("jo", JOS, &device()).await);
    next_code(&s);
    let taken = s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await.unwrap();
    assert_eq!(taken.return_to, None);
}

/// Sets `name`'s password hash to the owner's, as a password set by an
/// administrator would change it, without ending anything.
async fn swap_hash(executor: &mut sqlx::SqliteConnection, name: &str) {
    sqlx::query(
        "UPDATE accounts SET password_hash = (SELECT password_hash FROM accounts WHERE name = 'owner') WHERE name = ?1",
    )
    .bind(name)
    .execute(executor)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_password_changed_mid_sign_in_stops_the_old_one_signing_in() {
    let s = setup().await;
    let (_, _) = jo(&s).await;

    // The old password is checked, and its session waits for the write:
    // the new password's is written first.
    let mut tx = s.db.write().await.unwrap();
    swap_hash(&mut tx, "jo").await;
    let accounts = s.accounts.clone();
    let signing_in = tokio::spawn(async move { accounts.sign_in("jo", JOS, &device()).await });
    // Long enough for the old password to be read and checked (outside
    // the write); were it read after, it's wrong anyway.
    tokio::time::sleep(Duration::from_secs(1)).await;
    tx.commit().await.unwrap();
    let refused = signing_in.await.unwrap().unwrap_err();
    assert!(matches!(refused, AccountsError::WrongNameOrPassword), "{refused:?}");
}

#[tokio::test]
async fn a_password_changed_while_the_second_step_waits_stops_its_sign_in() {
    let s = setup().await;
    let (jo, _) = jo(&s).await;
    let (app, _) = turn_on(&s, &jo).await;
    let due = due(s.accounts.sign_in("jo", JOS, &device()).await);
    let mut tx = s.db.write().await.unwrap();
    swap_hash(&mut tx, "jo").await;
    tx.commit().await.unwrap();
    // Said before anything about the code: a used one too.
    let used = s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await.unwrap_err();
    assert!(matches!(used, AccountsError::SecondStepGone), "the old password's sign-in starts again: {used:?}");
}

#[tokio::test]
async fn a_sign_in_its_password_change_stopped_leaves_the_recovery_code_unused() {
    let s = setup().await;
    let (jo, _) = jo(&s).await;
    let (_, codes) = turn_on(&s, &jo).await;
    let due = due(s.accounts.sign_in("jo", JOS, &device()).await);
    let mut tx = s.db.write().await.unwrap();
    swap_hash(&mut tx, "jo").await;
    tx.commit().await.unwrap();
    let gone = s.accounts.second_step(due.ticket.expose(), &codes[0]).await.unwrap_err();
    assert!(matches!(gone, AccountsError::SecondStepGone), "{gone:?}");
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recovery_codes WHERE account_id = ?1")
        .bind(jo.account)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(left, 10, "the recovery code is still there to use");
}

#[tokio::test]
async fn a_password_changed_while_a_recovery_code_is_taken_leaves_it_unused() {
    let s = setup().await;
    let (jo, _) = jo(&s).await;
    let (_, codes) = turn_on(&s, &jo).await;
    let due = due(s.accounts.sign_in("jo", JOS, &device()).await);

    // The password changes in a write the second step waits on: it reads
    // the old one, and its code, before that commits.
    let mut tx = s.db.write().await.unwrap();
    swap_hash(&mut tx, "jo").await;
    let accounts = s.accounts.clone();
    let code = codes[0].clone();
    let ticket = due.ticket.expose().to_owned();
    let taking = tokio::spawn(async move { accounts.second_step(&ticket, &code).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    tx.commit().await.unwrap();
    let gone = taking.await.unwrap().unwrap_err();
    assert!(matches!(gone, AccountsError::SecondStepGone), "{gone:?}");
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recovery_codes WHERE account_id = ?1")
        .bind(jo.account)
        .fetch_one(s.db.read())
        .await
        .unwrap();
    assert_eq!(left, 10, "used up only with the session, in one write");
}

#[tokio::test]
async fn a_sign_in_waits_on_after_a_read_fails() {
    let s = setup().await;
    let (jo, _) = jo(&s).await;
    let (app, _) = turn_on(&s, &jo).await;
    let due = due(s.accounts.sign_in("jo", JOS, &device()).await);

    // The two-step row can't be read for a moment.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("ALTER TABLE two_step RENAME TO two_step_away").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    next_code(&s);
    let failed = s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await.unwrap_err();
    assert!(matches!(failed, AccountsError::Db(_)), "{failed:?}");
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("ALTER TABLE two_step_away RENAME TO two_step").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    // The sign-in still waits: its next try signs in.
    s.accounts.second_step(due.ticket.expose(), &app.code(&s)).await.unwrap();
}

#[tokio::test]
async fn the_command_line_resets_the_owners_two_step_and_signs_them_out() {
    let s = setup().await;
    let (_, codes) = turn_on(&s, &s.owner).await;
    let first = due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    let signed_in = s.accounts.second_step(first.ticket.expose(), &codes[0]).await.unwrap();
    let waiting = due(s.accounts.sign_in("owner", PASSWORD, &device()).await);
    let missing = s.accounts.reset_two_step("nobody").await.unwrap_err();
    assert!(matches!(missing, AccountsError::NotFound), "{missing:?}");
    // The name as sign-in takes it.
    let reset = s.accounts.reset_two_step(" Owner ").await.unwrap();
    assert_eq!(
        (reset.name.as_str(), reset.owner, reset.two_step_on, reset.passkeys_removed),
        ("owner", true, false, 0)
    );
    assert!(s.accounts.session(signed_in.signed_in.token.expose()).await.unwrap().is_none(), "signed out everywhere");
    let gone = s.accounts.second_step(waiting.ticket.expose(), &codes[1]).await.unwrap_err();
    assert!(matches!(gone, AccountsError::SecondStepGone), "{gone:?}");
    s.accounts.sign_in("owner", PASSWORD, &device()).await.unwrap();
    let again = s.accounts.reset_two_step("owner").await.unwrap_err();
    assert!(matches!(again, AccountsError::Conflict(Clash::TwoStepOff)), "{again:?}");
}

#[tokio::test]
async fn the_command_line_resets_a_password_and_signs_the_account_out() {
    let s = setup().await;
    let (jo, token) = jo(&s).await;
    let made = s.accounts.make_app_password(&jo, "Kodi").await.unwrap();
    let weak = s.accounts.reset_password("jo", "jo").await.unwrap_err();
    assert!(matches!(weak, AccountsError::Invalid { .. }), "{weak:?}");
    let reset = s.accounts.reset_password("jo", "a brand new password").await.unwrap();
    assert_eq!((reset.owner, reset.two_step_on, reset.password_sign_in), (false, false, true));
    assert!(s.accounts.session(&token).await.unwrap().is_none(), "signed out everywhere");
    let old = s.accounts.sign_in("jo", JOS, &device()).await.unwrap_err();
    assert!(matches!(old, AccountsError::WrongNameOrPassword), "{old:?}");
    let gone = s.accounts.jellyfin_sign_in("jo", made.password.expose(), &app_device(), &device()).await.unwrap_err();
    assert!(matches!(gone, AccountsError::WrongNameOrPassword), "app passwords end: {gone:?}");
    // Chosen by whoever ran the command: no change asked for.
    let signed_in = s.accounts.sign_in("jo", "a brand new password", &device()).await.unwrap();
    let jo = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    assert!(!s.accounts.me(jo.account, jo.profile).await.unwrap().unwrap().password_change_needed);
    // Two-step stays as it was.
    turn_on(&s, &jo).await;
    let reset = s.accounts.reset_password("jo", "another new password").await.unwrap();
    assert!(reset.two_step_on);
    due(s.accounts.sign_in("jo", "another new password", &device()).await);
}

#[tokio::test]
async fn changing_email_needs_both_steps_even_just_after_signing_in() {
    use accounts::email::{Change, Proof};
    let s = setup().await;
    let (app, _) = turn_on(&s, &s.owner).await;
    let here = device();
    let proof = || Proof::Password { password: PASSWORD, device: &here, at_home: true };
    let change = || Change::Set("alex@example.com");
    assert!(s.accounts.change_email(&s.owner, change(), proof(), None).await.is_err());
    next_code(&s);
    s.accounts.change_email(&s.owner, change(), proof(), Some(Given::Code(&app.code(&s)))).await.unwrap();
    assert!(
        s.accounts.change_email(&s.owner, Change::Remove, proof(), Some(Given::Code(&app.code(&s)))).await.is_err()
    );
}
