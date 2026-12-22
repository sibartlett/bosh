//! Passkeys (accounts.md#passkeys): adding them, at most 10; signing in
//! with one by itself; one as the second step after a password, meeting
//! two-step when it's required; confirming with one; where they belong,
//! and answers from anywhere else refused; counters that go back refused;
//! and the rules for removing them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use accounts::passkeys::{Follow, Given, PasskeyRefused};
use accounts::two_step::{SignInSettingsChange, Way};
use accounts::{AccountsError, Clash, Device, Forbid, Refused, SessionViewer};

use crate::soft_passkey::SoftPasskey;
use crate::sso::{PASSWORD, Setup, device, setup};

const HERE: &str = "https://bosh.example.com";

/// Passkeys belong at `address`, by the owner's choice.
async fn belong_at(s: &Setup, address: &str) {
    let change = SignInSettingsChange { passkeys_address: Some(address.into()), ..Default::default() };
    s.accounts.change_sign_in_settings(&s.owner, change).await.unwrap();
}

/// Adds a passkey to `viewer`'s account from `device`, with the password.
async fn add(s: &Setup, viewer: &SessionViewer, authenticator: &mut SoftPasskey) -> Option<Vec<String>> {
    let options = s.accounts.begin_adding_passkey(viewer, Some(PASSWORD), None, &device()).await.unwrap();
    assert_eq!(options["publicKey"]["authenticatorSelection"]["residentKey"], "required", "kept on the device");
    let answer = authenticator.create(&options);
    s.accounts.add_passkey(viewer, &answer, "Chrome on a Mac").await.unwrap().recovery_codes
}

/// Signs in with a passkey by itself.
async fn sign_in(s: &Setup, authenticator: &mut SoftPasskey) -> Result<accounts::SignedIn, AccountsError> {
    let challenge = s.accounts.begin_passkey_sign_in(&device()).await.unwrap();
    assert_eq!(challenge.options["mediation"], "conditional", "offered as the name is typed");
    let answer = authenticator.get(&challenge.options);
    s.accounts.passkey_sign_in(&challenge.id, &answer, &device()).await
}

fn refused(result: Result<impl std::fmt::Debug, AccountsError>) -> PasskeyRefused {
    match result {
        Err(AccountsError::PasskeyRefused(why)) => why,
        other => panic!("not refused: {other:?}"),
    }
}

const JOS: &str = "jo's own long password";

/// A member, "jo", signed in with the password just now, and the
/// session's token.
async fn jo(s: &Setup) -> (SessionViewer, String) {
    s.accounts.make_account(&s.owner, "jo", PASSWORD, Some("Jo")).await.unwrap();
    let signed_in = s.accounts.sign_in("jo", PASSWORD, &device()).await.unwrap();
    let token = signed_in.token.expose().to_owned();
    let viewer = s.accounts.session(&token).await.unwrap().unwrap();
    // Made with a password the administrator chose: chosen again first.
    s.accounts.change_password(&viewer, PASSWORD, None, JOS, false, &device()).await.unwrap();
    (s.accounts.session(&token).await.unwrap().unwrap(), token)
}

#[tokio::test]
async fn nothing_is_offered_until_the_owner_chooses_where_they_belong() {
    let s = setup().await;
    assert!(matches!(
        s.accounts.begin_passkey_sign_in(&device()).await,
        Err(AccountsError::Conflict(Clash::NoPasskeysPlace))
    ));
    let adding = s.accounts.begin_adding_passkey(&s.owner, Some(PASSWORD), None, &device()).await;
    assert!(matches!(adding, Err(AccountsError::Conflict(Clash::NoPasskeysPlace))), "{adding:?}");
    for wrong in ["http://bosh.example.com", "https://192.168.1.20", "https://bosh.example.com/web"] {
        let change = SignInSettingsChange { passkeys_address: Some(wrong.into()), ..Default::default() };
        let result = s.accounts.change_sign_in_settings(&s.owner, change).await;
        assert!(matches!(result, Err(AccountsError::Invalid { field: "passkeys_address", .. })), "{wrong}: {result:?}");
    }
    belong_at(&s, "https://Bosh.Example.com/").await;
    let settings = s.accounts.sign_in_settings(&s.owner).await.unwrap();
    let place = settings.passkeys.unwrap();
    assert_eq!((place.address.as_str(), place.name.as_str()), (HERE, "bosh.example.com"));
}

#[tokio::test]
async fn a_passkey_signs_in_by_itself_as_both_steps() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    assert_eq!(add(&s, &s.owner, &mut phone).await, None, "two-step stays as it was");
    let own = s.accounts.own_passkeys(&s.owner).await.unwrap();
    assert_eq!(own.passkeys.len(), 1);
    assert_eq!(own.passkeys[0].name, "Chrome on a Mac");
    assert!(own.passkeys[0].works && own.passkeys[0].last_used.is_none());
    assert!(s.accounts.has_second_step(s.owner.account).await.unwrap(), "a passkey is a second step");
    assert!(!s.accounts.two_step_on(s.owner.account).await.unwrap());

    let signed_in = sign_in(&s, &mut phone).await.unwrap();
    assert_eq!(signed_in.me.account, s.owner.account);
    let viewer = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    assert!(viewer.confirmed, "it counts as confirming");
    s.accounts.administration(&viewer).await.unwrap();
    let own = s.accounts.own_passkeys(&viewer).await.unwrap();
    assert!(own.passkeys[0].here && own.passkeys[0].last_used.is_some(), "used to sign in here");

    // Each challenge is answered once.
    let challenge = s.accounts.begin_passkey_sign_in(&device()).await.unwrap();
    let answer = phone.get(&challenge.options);
    s.accounts.passkey_sign_in(&challenge.id, &answer, &device()).await.unwrap();
    assert_eq!(refused(s.accounts.passkey_sign_in(&challenge.id, &answer, &device()).await), PasskeyRefused::Gone);
}

#[tokio::test]
async fn a_counter_gone_back_another_origin_and_another_name_are_refused() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut phone).await;
    sign_in(&s, &mut phone).await.unwrap();
    sign_in(&s, &mut phone).await.unwrap();

    // A copy of it, whose counter is behind.
    phone.counter_override = Some(1);
    assert_eq!(refused(sign_in(&s, &mut phone).await), PasskeyRefused::Failed, "a copy");
    phone.counter_override = None;

    // A page elsewhere, proxying the challenge.
    phone.origin = "https://bosh.example.net".into();
    assert_eq!(refused(sign_in(&s, &mut phone).await), PasskeyRefused::Failed, "another origin");
    phone.origin = "https://bosh.example.com:8443".into();
    assert_eq!(refused(sign_in(&s, &mut phone).await), PasskeyRefused::Failed, "another port");
    phone.origin = HERE.into();
    phone.rp_id_override = Some("example.net".into());
    assert_eq!(refused(sign_in(&s, &mut phone).await), PasskeyRefused::Failed, "another site's name");
    phone.rp_id_override = None;
    sign_in(&s, &mut phone).await.unwrap();

    // A passkey of no account here.
    let mut stranger = SoftPasskey::at(HERE);
    let options = s.accounts.begin_adding_passkey(&s.owner, Some(PASSWORD), None, &device()).await.unwrap();
    stranger.create(&options);
    assert_eq!(refused(sign_in(&s, &mut stranger).await), PasskeyRefused::Unknown);
}

#[tokio::test]
async fn an_account_has_at_most_ten() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut keys = SoftPasskey::at(HERE);
    for _ in 0..10 {
        add(&s, &s.owner, &mut keys).await;
    }
    let eleventh = s.accounts.begin_adding_passkey(&s.owner, Some(PASSWORD), None, &device()).await;
    assert!(matches!(eleventh, Err(AccountsError::Conflict(Clash::TooManyPasskeys))), "{eleventh:?}");
    let wrong = s.accounts.begin_adding_passkey(&s.owner, Some("wrong"), None, &device()).await;
    assert!(matches!(wrong, Err(AccountsError::Conflict(Clash::TooManyPasskeys))), "said before the password");
    let own = s.accounts.own_passkeys(&s.owner).await.unwrap();
    s.accounts.rename_passkey(&s.owner, own.passkeys[0].id, "iPhone").await.unwrap();
    s.accounts.remove_passkey(&s.owner, own.passkeys[1].id).await.unwrap();
    let own = s.accounts.own_passkeys(&s.owner).await.unwrap();
    assert_eq!((own.passkeys.len(), own.passkeys[0].name.as_str()), (9, "iPhone"));
    add(&s, &s.owner, &mut keys).await;
}

#[tokio::test]
async fn adding_one_takes_the_password() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let none = s.accounts.begin_adding_passkey(&s.owner, None, None, &device()).await;
    assert!(matches!(none, Err(AccountsError::Invalid { field: "password", .. })), "{none:?}");
    let wrong = s.accounts.begin_adding_passkey(&s.owner, Some("wrong"), None, &device()).await;
    assert!(matches!(wrong, Err(AccountsError::WrongPassword)), "{wrong:?}");
}

#[tokio::test]
async fn a_passkey_is_the_second_step_after_a_password() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut phone).await;
    // Two-step on with passkeys alone, taste call 7: recovery codes come.
    let options = s.accounts.begin_own_passkey(&s.owner).await.unwrap();
    let codes =
        s.accounts.turn_on_with_passkeys(&s.owner, Some(PASSWORD), &phone.get(&options), &device()).await.unwrap();
    assert_eq!(codes.len(), 10);
    let view = s.accounts.own_two_step(&s.owner).await.unwrap();
    assert!(view.on && view.app_added.is_none());

    let due = match s.accounts.sign_in("owner", PASSWORD, &device()).await {
        Err(AccountsError::TwoStepDue(due)) => due,
        other => panic!("no second step: {other:?}"),
    };
    assert_eq!(due.asked.ways, vec![Way::Passkey, Way::Recovery]);
    let ticket = due.ticket.expose().to_owned();
    // Another account's passkey isn't this one's second step.
    let options = s.accounts.begin_second_step_passkey(&ticket).await.unwrap();
    let mut wrong = phone.get(&options);
    wrong["response"]["clientDataJSON"] = "e30".into();
    let failed = s.accounts.second_step_passkey(&ticket, &wrong).await;
    assert_eq!(refused(failed), PasskeyRefused::Failed);
    // Still waiting: asked again, it works.
    let options = s.accounts.begin_second_step_passkey(&ticket).await.unwrap();
    let answer = phone.get(&options);
    let taken = s.accounts.second_step_passkey(&ticket, &answer).await;
    let taken = taken.unwrap();
    assert_eq!(taken.signed_in.me.account, s.owner.account);

    // And it confirms changes after the password.
    let options = s.accounts.begin_own_passkey(&s.owner).await.unwrap();
    let answer = phone.get(&options);
    let given = Given::Passkey { session: s.owner.session, credential: &answer };
    s.accounts.new_recovery_codes(&s.owner, PASSWORD, Some(given), &device()).await.unwrap();
}

#[tokio::test]
async fn confirming_for_administration_with_a_passkey() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut phone).await;
    let options = s.accounts.begin_own_passkey(&s.owner).await.unwrap();
    s.accounts.confirm_with_passkey(&s.owner, &phone.get(&options)).await.unwrap();
    // A challenge given to another session isn't this one's.
    let options = s.accounts.begin_own_passkey(&s.owner).await.unwrap();
    let other = SessionViewer { session: uuid::Uuid::from_u128(77), ..s.owner };
    assert_eq!(refused(s.accounts.confirm_with_passkey(&other, &phone.get(&options)).await), PasskeyRefused::Gone);
}

#[tokio::test]
async fn asking_for_many_sign_in_challenges_pushes_out_no_confirmation() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut phone).await;
    let options = s.accounts.begin_own_passkey(&s.owner).await.unwrap();
    for n in 0..1100 {
        let from = Device { address: Some(format!("10.0.{}.{}", n / 200, n % 200 + 1).parse().unwrap()), ..device() };
        s.accounts.begin_passkey_sign_in(&from).await.unwrap();
    }
    s.accounts.confirm_with_passkey(&s.owner, &phone.get(&options)).await.unwrap();
}

#[tokio::test]
async fn a_flood_of_sign_in_challenges_pushes_out_its_own() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut phone).await;
    // Someone's, then a flood from many networks, each within its limit.
    let someones = s.accounts.begin_passkey_sign_in(&device()).await.unwrap();
    for n in 0..1100 {
        let from = format!("2001:db8:{}::{}", n / 50, n % 50 + 1);
        let from = Device { address: Some(from.parse().unwrap()), ..device() };
        s.accounts.begin_passkey_sign_in(&from).await.unwrap();
    }
    let answer = phone.get(&someones.options);
    s.accounts.passkey_sign_in(&someones.id, &answer, &device()).await.expect("not pushed out");
}

#[tokio::test]
async fn passkeys_meet_two_step_when_its_required() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let (jo, token) = jo(&s).await;
    let mut jos = SoftPasskey::at(HERE);
    add_with(&s, &jo, &mut jos, JOS).await;
    let mut owners = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut owners).await;

    // The owner's passkey is a second step: they can require it, and theirs
    // turns on with its recovery codes at once.
    let change = SignInSettingsChange { two_step_required: Some(true), ..Default::default() };
    let settings = s.accounts.change_sign_in_settings(&s.owner, change).await.unwrap();
    assert_eq!(settings.recovery_codes.as_ref().map(Vec::len), Some(10));
    assert!(settings.without_second_step.is_empty());

    // Jo isn't signed out; theirs turns on, codes due at the next sign-in.
    assert!(s.accounts.session(&token).await.unwrap().is_some(), "not signed out");
    let me = s.accounts.me(jo.account, jo.profile).await.unwrap().unwrap();
    assert!(me.recovery_codes_due && me.second_step && !me.two_step_setup_needed);
    assert_eq!(s.accounts.due_recovery_codes(&jo).await.unwrap().len(), 10);
    let again = s.accounts.due_recovery_codes(&jo).await;
    assert!(matches!(again, Err(AccountsError::Conflict(Clash::RecoveryCodesNotDue))), "shown once");

    // Their passkey is now the second step after a password.
    let due = match s.accounts.sign_in("jo", JOS, &device()).await {
        Err(AccountsError::TwoStepDue(due)) => due,
        other => panic!("no second step: {other:?}"),
    };
    assert_eq!(due.asked.ways, vec![Way::Passkey, Way::Recovery]);

    // Its last second step can't go while it's required.
    let own = s.accounts.own_passkeys(&jo).await.unwrap();
    let last = s.accounts.remove_passkey(&jo, own.passkeys[0].id).await;
    assert!(matches!(last, Err(AccountsError::Conflict(Clash::LastSecondStep))), "{last:?}");

    // Nor when it isn't: turning two-step off asks the password and a
    // second step, which removing it doesn't.
    let change = SignInSettingsChange { two_step_required: Some(false), ..Default::default() };
    s.accounts.change_sign_in_settings(&s.owner, change).await.unwrap();
    let last = s.accounts.remove_passkey(&jo, own.passkeys[0].id).await;
    assert!(matches!(last, Err(AccountsError::Conflict(Clash::LastSecondStep))), "{last:?}");
    assert!(s.accounts.has_second_step(jo.account).await.unwrap());
}

#[tokio::test]
async fn adding_one_while_setting_two_step_up_turns_it_on() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut owners = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut owners).await;
    s.accounts.make_account(&s.owner, "kim", PASSWORD, None).await.unwrap();
    let change = SignInSettingsChange { two_step_required: Some(true), ..Default::default() };
    s.accounts.change_sign_in_settings(&s.owner, change).await.unwrap();
    // Kim sets it up before anything else: no password asked again.
    let signed_in = s.accounts.sign_in("kim", PASSWORD, &device()).await.unwrap();
    let token = signed_in.token.expose().to_owned();
    let kim = s.accounts.session(&token).await.unwrap().unwrap();
    assert!(kim.two_step_setup_needed);
    let options = s.accounts.begin_adding_passkey(&kim, None, None, &device()).await.unwrap();
    let mut kims = SoftPasskey::at(HERE);
    let added = s.accounts.add_passkey(&kim, &kims.create(&options), "Safari on an iPhone").await.unwrap();
    assert_eq!(added.recovery_codes.map(|c| c.len()), Some(10));
    let kim = s.accounts.session(&token).await.unwrap().unwrap();
    assert!(!kim.two_step_setup_needed);
}

#[tokio::test]
async fn passkeys_made_at_another_name_stop_working() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut phone).await;
    belong_at(&s, "https://media.example.org").await;
    let settings = s.accounts.sign_in_settings(&s.owner).await.unwrap();
    assert_eq!(settings.passkeys_made_at, vec![("bosh.example.com".to_owned(), 1)]);
    let own = s.accounts.own_passkeys(&s.owner).await.unwrap();
    assert!(!own.passkeys[0].works);
    assert!(!s.accounts.has_second_step(s.owner.account).await.unwrap());
    // Asked at the new name, the old passkey's answer isn't one here.
    let challenge = s.accounts.begin_passkey_sign_in(&device()).await.unwrap();
    let old = phone.sign(&phone.ids()[0], challenge.options["publicKey"]["challenge"].as_str().unwrap());
    assert_eq!(refused(s.accounts.passkey_sign_in(&challenge.id, &old, &device()).await), PasskeyRefused::Unknown);
    // It can still be removed.
    s.accounts.remove_passkey(&s.owner, own.passkeys[0].id).await.unwrap();
}

#[tokio::test]
async fn an_administrators_turn_off_removes_passkeys_only_when_asked() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let (jo, _) = jo(&s).await;
    let mut jos = SoftPasskey::at(HERE);
    add_with(&s, &jo, &mut jos, JOS).await;
    let options = s.accounts.begin_own_passkey(&jo).await.unwrap();
    let answer = jos.get(&options);
    s.accounts.turn_on_with_passkeys(&jo, Some(JOS), &answer, &device()).await.unwrap();
    s.accounts.turn_off_two_step_for(&s.owner, jo.account, false).await.unwrap();
    let jo = signed_in_as_with(&s, "jo", JOS).await;
    assert_eq!(s.accounts.own_passkeys(&jo).await.unwrap().passkeys.len(), 1, "kept");
    let options = s.accounts.begin_own_passkey(&jo).await.unwrap();
    let answer = jos.get(&options);
    s.accounts.turn_on_with_passkeys(&jo, Some(JOS), &answer, &device()).await.unwrap();
    s.accounts.turn_off_two_step_for(&s.owner, jo.account, true).await.unwrap();
    let jo = signed_in_as_with(&s, "jo", JOS).await;
    assert!(s.accounts.own_passkeys(&jo).await.unwrap().passkeys.is_empty(), "removed");
}

#[tokio::test]
async fn turned_off_while_required_their_passkeys_go_too() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let (jo, _) = jo(&s).await;
    let mut jos = SoftPasskey::at(HERE);
    add_with(&s, &jo, &mut jos, JOS).await;
    let mut owners = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut owners).await;
    let change = SignInSettingsChange { two_step_required: Some(true), ..Default::default() };
    s.accounts.change_sign_in_settings(&s.owner, change).await.unwrap();
    s.accounts.turn_off_two_step_for(&s.owner, jo.account, false).await.unwrap();
    // Kept, they'd meet it again: removed, and jo sets it up again.
    assert!(!s.accounts.two_step_on(jo.account).await.unwrap());
    let jo = signed_in_as_with(&s, "jo", JOS).await;
    assert!(jo.two_step_setup_needed);
    assert!(s.accounts.own_passkeys(&jo).await.unwrap().passkeys.is_empty(), "removed");
}

#[tokio::test]
async fn they_follow_boshs_address_unless_the_owner_chose_another_or_wasnt_asked() {
    let s = setup().await;
    let there = "https://media.example.org";
    let saved = |before| Follow::Saved { by: s.owner.account, before };
    // Where they belong once Bosh's address is `now`.
    let follow = async |now: &str, why: Follow<'_>| {
        s.accounts.passkeys_follow(now, why).await.unwrap();
        s.accounts.passkeys_place().await.unwrap().unwrap().address
    };
    let choose = async |address: &str, boshs: Option<&str>| {
        let change = SignInSettingsChange {
            passkeys_address: Some(address.into()),
            boshs_address: boshs.map(Into::into),
            ..Default::default()
        };
        s.accounts.change_sign_in_settings(&s.owner, change).await.unwrap();
    };
    assert_eq!(follow(HERE, Follow::Started).await, HERE, "they belonged nowhere");
    assert_eq!(follow(there, Follow::Started).await, there, "none was made");
    // As after a mistyped name was taken out again.
    assert_eq!(follow(HERE, saved(None)).await, HERE);

    // The only one there was to choose, before Bosh had an address.
    choose(there, None).await;
    assert_eq!(follow(HERE, Follow::Started).await, HERE);
    assert_eq!(follow("https://xn--a.example.com", Follow::Started).await, HERE, "no passkey works there");

    // The owner's choice stands, until Bosh's address is the same.
    choose(there, Some(HERE)).await;
    assert_eq!(follow(HERE, Follow::Started).await, there);
    assert_eq!(follow(HERE, saved(Some(HERE))).await, there);
    assert_eq!(follow(there, Follow::Started).await, there);
    assert_eq!(follow(HERE, Follow::Started).await, HERE);

    let mut owners = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut owners).await;
    let works = async || s.accounts.own_passkeys(&s.owner).await.unwrap().passkeys[0].works;
    assert_eq!(follow(there, Follow::Started).await, HERE, "it would stop working");
    assert_eq!(follow(there, saved(None)).await, HERE, "the owner wasn't asked about it");
    let other_port = "https://bosh.example.com:8443";
    assert_eq!(follow(other_port, Follow::Started).await, other_port, "the name is the same");
    assert!(works().await);
    assert_eq!(follow(there, saved(Some(other_port))).await, there, "the owner was asked");
    assert!(!works().await);
    // Put back at Bosh's address by hand, they follow it again.
    choose(HERE, Some(HERE)).await;
    assert_eq!(follow(there, saved(Some(HERE))).await, there);
}

#[tokio::test]
async fn a_start_that_moves_them_leaves_everyones_two_step_on() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    // On, with its passkeys made elsewhere and its recovery codes used up.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("INSERT INTO two_step (account_id, created) VALUES (?1, 1)")
        .bind(s.owner.account)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    s.accounts.passkeys_follow("https://media.example.org", Follow::Started).await.unwrap();
    assert_eq!(s.accounts.passkeys_place().await.unwrap().unwrap().address, "https://media.example.org");
    let on: i64 = sqlx::query_scalar("SELECT count(*) FROM two_step").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(on, 1, "a password alone still doesn't sign in");
}

#[tokio::test]
async fn requiring_it_while_moving_the_only_passkey_away_is_refused() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut owners = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut owners).await;
    let change = SignInSettingsChange {
        two_step_required: Some(true),
        passkeys_address: Some("https://media.example.org".into()),
        ..Default::default()
    };
    let refused = s.accounts.change_sign_in_settings(&s.owner, change).await;
    assert!(matches!(refused, Err(AccountsError::Forbidden(Forbid::NoSecondStep))), "{refused:?}");
    let own = s.accounts.own_passkeys(&s.owner).await.unwrap();
    assert!(own.passkeys[0].works, "nothing moved");
}

#[tokio::test]
async fn password_sign_in_goes_off_only_if_moving_passkeys_leaves_nobody_with_only_a_password() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let (jo, _) = jo(&s).await;
    let mut jos = SoftPasskey::at(HERE);
    add_with(&s, &jo, &mut jos, JOS).await;
    let change = SignInSettingsChange {
        passkeys_address: Some("https://media.example.org".into()),
        password_sign_in: Some(false),
        ..Default::default()
    };
    let refused = s.accounts.change_sign_in_settings(&s.owner, change).await;
    assert!(matches!(&refused, Err(AccountsError::PasswordOnly(named)) if named.len() == 1), "{refused:?}");
    assert!(s.accounts.own_passkeys(&jo).await.unwrap().passkeys[0].works, "nothing moved");
}

#[tokio::test]
async fn confirming_with_no_password_asks_for_it() {
    let s = setup().await;
    let asked = s.accounts.confirm(&s.owner, "", None, &device(), false).await;
    assert!(
        matches!(asked, Err(AccountsError::Invalid { field: "password", why: Refused::PasswordNeeded })),
        "{asked:?}"
    );
}

async fn add_with(s: &Setup, viewer: &SessionViewer, authenticator: &mut SoftPasskey, password: &str) {
    let options = s.accounts.begin_adding_passkey(viewer, Some(password), None, &device()).await.unwrap();
    s.accounts.add_passkey(viewer, &authenticator.create(&options), "Phone").await.unwrap();
}

async fn signed_in_as_with(s: &Setup, name: &str, password: &str) -> SessionViewer {
    let signed_in = s.accounts.sign_in(name, password, &device()).await.unwrap();
    s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap()
}

#[tokio::test]
async fn the_command_lines_two_step_reset_removes_passkeys_too() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut phone).await;
    let reset = s.accounts.reset_two_step("owner").await.unwrap();
    assert_eq!(reset.passkeys_removed, 1);
    assert!(!s.accounts.has_second_step(s.owner.account).await.unwrap());
    assert_eq!(refused(sign_in(&s, &mut phone).await), PasskeyRefused::Unknown);
}

#[tokio::test]
async fn the_command_lines_two_step_reset_never_turns_password_sign_in_back_on() {
    let s = setup().await;
    belong_at(&s, HERE).await;
    let (jo, _) = jo(&s).await;
    let mut jos = SoftPasskey::at(HERE);
    add_with(&s, &jo, &mut jos, JOS).await;
    let off = SignInSettingsChange { password_sign_in: Some(false), ..Default::default() };
    s.accounts.change_sign_in_settings(&s.owner, off).await.unwrap();
    let refused = s.accounts.reset_two_step("jo").await.unwrap_err();
    assert!(matches!(refused, AccountsError::Conflict(Clash::OnlyWayInWhileOff)), "{refused:?}");
    assert!(!s.accounts.password_sign_in().await.unwrap());
    assert_eq!(s.accounts.own_passkeys(&jo).await.unwrap().passkeys.len(), 1, "nothing changed");
}

#[tokio::test]
async fn a_passkey_alone_confirms_an_email_change_once() {
    use accounts::{
        email::{Change, Proof},
        passkeys::Given,
    };
    let s = setup().await;
    belong_at(&s, HERE).await;
    let mut phone = SoftPasskey::at(HERE);
    add(&s, &s.owner, &mut phone).await;
    let options = s.accounts.begin_own_passkey(&s.owner).await.unwrap();
    let credential = phone.get(&options);
    let change = || {
        s.accounts.change_email(
            &s.owner,
            Change::Set("bo@example.com"),
            Proof::Passkey,
            Some(Given::Passkey { session: s.owner.session, credential: &credential }),
        )
    };
    change().await.unwrap();
    assert!(change().await.is_err());
}
