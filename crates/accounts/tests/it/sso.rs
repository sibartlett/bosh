//! Single sign-on's identity layer against a fake provider
//! (accounts.md#the-identity-layer): linking by invitation, from the
//! account and automatically, refusals, administration by a group, confirming
//! through the provider, unlinking, and the flow's binding to its browser.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use accounts::invitations::NewInvitation;
use accounts::sso::{
    Ask, Binding, Callback, Finished, FlowSecrets, Kind, KindError, KindFuture, KindProvider, NewAccounts,
    NewAccountsChange, ProviderChange, ProviderForm, Refusal, Start, StartingLimits, VerifiedIdentity,
};
use accounts::{Accounts, AccountsError, Clash, Device, Forbid, InvitationLimits, Refused, Role, SessionViewer};
use context::{Context, ManualClock, SeededRandom};
use uuid::Uuid;

pub(crate) const PASSWORD: &str = "correct horse battery";

/// A provider that signs in whoever the test says, as `oidc`.
#[derive(Default)]
pub(crate) struct Fake {
    pub(crate) next: Mutex<Option<Result<VerifiedIdentity, KindError>>>,
    asked: Mutex<Vec<Ask>>,
}

impl Kind for Fake {
    fn name(&self) -> &'static str {
        "oidc"
    }

    fn check<'a>(&'a self, settings: &'a serde_json::Value) -> KindFuture<'a, Result<serde_json::Value, KindError>> {
        Box::pin(async move {
            match settings["issuer"].as_str() {
                Some("https://down.example") => Err(KindError::Unreachable("refused".into())),
                Some("https://unsuitable.example") => Err(KindError::Refused("no PKCE".into())),
                Some(_) => Ok(settings.clone()),
                None => Err(KindError::Setting("issuer")),
            }
        })
    }

    fn same_provider(&self, a: &serde_json::Value, b: &serde_json::Value) -> bool {
        let issuer = |v: &serde_json::Value| v["issuer"].as_str().unwrap().trim_end_matches('/').to_owned();
        issuer(a) == issuer(b)
    }

    fn start<'a>(
        &'a self,
        provider: KindProvider<'a>,
        flow: &'a FlowSecrets,
        ask: Ask,
    ) -> KindFuture<'a, Result<String, KindError>> {
        self.asked.lock().unwrap().push(ask);
        assert_eq!(provider.secret, Some("s3cret"), "the secret is opened for the kind");
        assert_eq!(provider.redirect, "https://bosh.example/api/v1/auth/sso/callback");
        Box::pin(std::future::ready(Ok(format!("https://idp.example/authorize?state={}", flow.state))))
    }

    fn finish<'a>(
        &'a self,
        _: KindProvider<'a>,
        _: &'a FlowSecrets,
        _: &'a Callback,
    ) -> KindFuture<'a, Result<VerifiedIdentity, KindError>> {
        let next = self.next.lock().unwrap().take().expect("the test says who signs in");
        Box::pin(std::future::ready(next))
    }

    fn sign_out_address<'a>(
        &'a self,
        _: KindProvider<'a>,
        hint: Option<&'a str>,
        back_to: &'a str,
    ) -> KindFuture<'a, Option<String>> {
        Box::pin(std::future::ready(Some(format!(
            "https://idp.example/end?hint={}&back={back_to}",
            hint.unwrap_or("")
        ))))
    }
}

pub(crate) struct Setup {
    _dir: tempfile::TempDir,
    pub(crate) accounts: Accounts,
    pub(crate) db: db::Db,
    pub(crate) clock: Arc<ManualClock>,
    pub(crate) fake: Arc<Fake>,
    pub(crate) owner: SessionViewer,
    pub(crate) provider: Uuid,
}

/// The browser's flow cookie, as an HTTPS address sets it.
fn secure(binding: &str) -> Binding<'_> {
    Binding { secure: Some(binding), plain: None }
}

pub(crate) fn device() -> Device {
    Device {
        user_agent: "Firefox".into(),
        address: Some("192.168.1.2".parse::<IpAddr>().unwrap()),
        path_home: None,
        address_outside: true,
    }
}

pub(crate) fn identity(subject: &str, name: &str, groups: &[&str]) -> VerifiedIdentity {
    VerifiedIdentity {
        subject: subject.into(),
        name: Some(name.into()),
        groups: groups.iter().map(|g| g.to_string()).collect(),
        second_factor: false,
        auth_time: None,
        sign_out_hint: Some("id.token.hint".into()),
    }
}

pub(crate) async fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let context = Context::new(clock.clone(), Arc::new(SeededRandom::new(9)));
    let fake = Arc::new(Fake::default());
    let accounts = Accounts::new(context, db.clone()).with_secret_key(&[7; 32]).with_sign_in_kind(fake.clone());
    let code = accounts.setup_code().await.unwrap().unwrap();
    let signed_in = accounts.setup(&code, "owner", PASSWORD, None, &device()).await.unwrap();
    let owner = accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    let saved = accounts
        .save_sign_in_provider(
            &owner,
            ProviderForm {
                kind: "oidc".into(),
                name: "Authentik".into(),
                address: "https://bosh.example/".into(),
                settings: serde_json::json!({ "issuer": "https://idp.example", "client_id": "bosh" }),
                secret: Some(zeroize::Zeroizing::new("s3cret".into())),
                unlink: false,
            },
        )
        .await
        .unwrap();
    assert!(saved.enabled && saved.has_secret, "on once Check and save passes");
    assert_eq!(saved.address, "https://bosh.example");
    Setup { _dir: dir, accounts, db, clock, fake, owner, provider: saved.id }
}

impl Setup {
    /// Writes to the database as the server never would.
    pub(crate) async fn tamper(&self, sql: &'static str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// The sign-out hints sessions keep, as they're kept.
    async fn hints_kept(&self) -> Vec<Vec<u8>> {
        sqlx::query_scalar("SELECT sign_out_hint_sealed FROM sessions WHERE sign_out_hint_sealed IS NOT NULL")
            .fetch_all(self.db.read())
            .await
            .unwrap()
    }

    /// Starts `start` and finishes it in the same browser, the provider
    /// answering `answer`; `session` is the browser's session, if any.
    pub(crate) async fn through(
        &self,
        start: Start<'_>,
        answer: Result<VerifiedIdentity, KindError>,
        session: Option<&str>,
    ) -> (Finished, String) {
        let started = self.accounts.sso_start(self.provider, start, None, false).await.unwrap();
        *self.fake.next.lock().unwrap() = Some(answer);
        let state = started.address.split("state=").nth(1).unwrap().to_owned();
        let callback = Callback { params: vec![("state".into(), state), ("code".into(), "c".into())] };
        let answered = self.accounts.sso_finish(&callback, secure(&started.binding), session, &device()).await.unwrap();
        assert_eq!(answered.https, Some(true), "the saved address is on HTTPS");
        (answered.finished, started.binding)
    }

    pub(crate) async fn sign_in(&self, who: VerifiedIdentity) -> Finished {
        self.through(Start::SignIn { device: &device() }, Ok(who), None).await.0
    }

    pub(crate) async fn new_accounts(
        &self,
        who: NewAccounts,
        group: Option<&str>,
        anyone_confirmed: bool,
    ) -> Result<(), AccountsError> {
        let change = ProviderChange {
            new_accounts: Some(NewAccountsChange {
                who,
                group: group.map(str::to_owned),
                starting: StartingLimits { libraries: None, age_limit: None, home: true },
                anyone_confirmed,
            }),
            ..ProviderChange::default()
        };
        self.accounts.change_sign_in_provider(&self.owner, self.provider, change).await.map(|_| ())
    }

    pub(crate) async fn admin_group(&self, group: &str) {
        let change = ProviderChange { admin_group: Some(Some(group.into())), ..ProviderChange::default() };
        self.accounts.change_sign_in_provider(&self.owner, self.provider, change).await.unwrap();
    }

    pub(crate) async fn viewer(&self, finished: &Finished) -> SessionViewer {
        let Finished::SignedIn { signed_in, .. } = finished else { panic!("not signed in: {finished:?}") };
        self.accounts.session(signed_in.token.expose()).await.unwrap().unwrap()
    }

    pub(crate) async fn invite(&self) -> String {
        let new = NewInvitation {
            note: String::new(),
            role: Role::Member,
            home: false,
            limits: InvitationLimits::default(),
            days: 7,
        };
        let (_, code) = self.accounts.make_invitation(&self.owner, new).await.unwrap();
        code.expose().to_owned()
    }
}

fn refused(finished: &Finished) -> Refusal {
    match finished {
        Finished::Refused { why, .. } => *why,
        other => panic!("not refused: {other:?}"),
    }
}

pub(crate) fn token(finished: &Finished) -> String {
    let Finished::SignedIn { signed_in, .. } = finished else { panic!("not signed in: {finished:?}") };
    signed_in.token.expose().to_owned()
}

#[tokio::test]
async fn with_accounts_for_nobody_an_unlinked_identity_is_refused_and_nothing_is_made() {
    let s = setup().await;
    let finished = s.sign_in(identity("sub-1", "sam", &[])).await;
    assert_eq!(refused(&finished), Refusal::NotLinked);
    assert_eq!(s.accounts.accounts(&s.owner).await.unwrap().len(), 1, "only the owner");
}

#[tokio::test]
async fn accounts_for_a_group_are_members_never_linked_by_name() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Group, Some("bosh-users"), false).await.unwrap();
    assert_eq!(refused(&s.sign_in(identity("sub-1", "owner", &["other"])).await), Refusal::NotInGroup);

    // Named as the owner is: a new account, made unique, never the owner's.
    let finished = s.sign_in(identity("sub-1", "owner", &["bosh-users"])).await;
    let viewer = s.viewer(&finished).await;
    assert_ne!(viewer.account, s.owner.account);
    assert_eq!(viewer.role, Role::Member);
    let account = s.accounts.account(&s.owner, viewer.account).await.unwrap();
    assert_eq!(account.name, "owner2");
    assert!(!account.password, "no password: it signs in through its link");
    assert!(account.home, "the starting limits the owner chose");

    // Leaving the group later keeps the account: the choice gates making it.
    let again = s.sign_in(identity("sub-1", "owner", &[])).await;
    assert_eq!(s.viewer(&again).await.account, viewer.account);
}

#[tokio::test]
async fn accounts_for_anyone_need_the_owners_word() {
    let s = setup().await;
    let err = s.new_accounts(NewAccounts::Anyone, None, false).await.unwrap_err();
    assert!(matches!(err, AccountsError::Conflict(Clash::AnyoneUnconfirmed)));
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let viewer = s.viewer(&s.sign_in(identity("sub-9", "kim", &[])).await).await;
    assert_eq!(viewer.role, Role::Member, "never an administrator");
    // A group with no name is refused.
    assert!(s.new_accounts(NewAccounts::Group, None, false).await.is_err());
}

#[tokio::test]
async fn an_invitation_is_accepted_through_the_provider_with_a_name_only() {
    let s = setup().await;
    let code = s.invite().await;
    let start = Start::Invitation { code: &code, device: &device() };
    let (finished, binding) = s.through(start, Ok(identity("sub-2", "priya", &[])), None).await;
    assert!(matches!(finished, Finished::Joining { .. }), "{finished:?}");
    let joining = s.accounts.sso_joining(secure(&binding)).await.unwrap().unwrap();
    assert_eq!(joining.suggested_name.as_deref(), Some("priya"));
    assert_eq!(joining.provider_name, "Authentik");

    // A name that's taken is refused, and another can be chosen.
    let err = s
        .accounts
        .sso_join(secure(&binding), "owner", accounts::invitations::JoinProfile::default(), &device())
        .await
        .unwrap_err();
    assert!(matches!(err, AccountsError::Invalid { field: "name", .. }));
    let signed_in = s
        .accounts
        .sso_join(secure(&binding), "priya", accounts::invitations::JoinProfile::default(), &device())
        .await
        .unwrap();
    assert!(
        s.accounts
            .sso_join(secure(&binding), "priya", accounts::invitations::JoinProfile::default(), &device())
            .await
            .is_err(),
        "used once"
    );

    // She signs in through the link from now on.
    let viewer = s.viewer(&s.sign_in(identity("sub-2", "priya", &[])).await).await;
    assert_eq!(viewer.account, signed_in.me.account);
}

#[tokio::test]
async fn an_identity_linked_elsewhere_is_refused_and_the_invitation_still_works() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    s.sign_in(identity("sub-3", "lee", &[])).await;
    let code = s.invite().await;
    let start = Start::Invitation { code: &code, device: &device() };
    let (finished, _) = s.through(start, Ok(identity("sub-3", "lee", &[])), None).await;
    assert_eq!(refused(&finished), Refusal::Taken);
    // Still usable, with another identity, asking the provider to show its sign-in.
    let started =
        s.accounts.sso_start(s.provider, Start::Invitation { code: &code, device: &device() }, None, true).await;
    assert!(started.is_ok());
    assert!(s.fake.asked.lock().unwrap().last().unwrap().show_sign_in);
}

#[tokio::test]
async fn linking_from_the_account_needs_it_confirmed_and_refuses_anothers_identity() {
    let s = setup().await;
    let make = |n: &str| n.to_owned();
    let member = s.accounts.make_account(&s.owner, &make("jo"), PASSWORD, None).await.unwrap();
    let jo = s.accounts.sign_in("jo", PASSWORD, &device()).await.unwrap();
    let jo_token = jo.token.expose().to_owned();
    let viewer = s.accounts.session(&jo_token).await.unwrap().unwrap();
    assert!(viewer.confirmed, "a password sign-in confirms it's them");

    let (finished, _) =
        s.through(Start::Link { viewer: &viewer }, Ok(identity("sub-4", "jo", &[])), Some(&jo_token)).await;
    assert!(matches!(finished, Finished::Linked { .. }), "{finished:?}");
    let links = s.accounts.own_sign_in(&viewer).await.unwrap().links;
    assert_eq!((links.len(), links[0].name.as_str()), (1, "jo"));
    assert_eq!(member.name, "jo");

    // Linking again through the same provider: it has a link.
    let err = s.accounts.sso_start(s.provider, Start::Link { viewer: &viewer }, None, false).await.unwrap_err();
    assert!(matches!(err, AccountsError::Conflict(Clash::AlreadyLinked)));

    // The owner can't link jo's identity.
    let (finished, _) = s.through(Start::Link { viewer: &s.owner }, Ok(identity("sub-4", "jo", &[])), None).await;
    assert_eq!(refused(&finished), Refusal::Refused, "the owner's flow isn't this browser's session");

    // Unconfirmed, linking asks first.
    s.clock.advance(Duration::from_secs(5 * 60 * 60));
    let stale = s.accounts.session(&jo_token).await.unwrap().unwrap();
    let err = s.accounts.sso_start(s.provider, Start::Link { viewer: &stale }, None, false).await.unwrap_err();
    assert!(matches!(err, AccountsError::ConfirmationRequired | AccountsError::Conflict(Clash::AlreadyLinked)));
}

#[tokio::test]
async fn a_flow_finishes_once_in_the_browser_that_started_it() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let started = s.accounts.sso_start(s.provider, Start::SignIn { device: &device() }, None, false).await.unwrap();
    let state = started.address.split("state=").nth(1).unwrap().to_owned();
    let callback = Callback { params: vec![("state".into(), state)] };
    *s.fake.next.lock().unwrap() = Some(Ok(identity("sub-5", "ash", &[])));
    let other = s.accounts.sso_finish(&callback, secure(&"ab".repeat(32)), None, &device()).await.unwrap().finished;
    assert_eq!(refused(&other), Refusal::Refused, "another browser");
    let again = s.accounts.sso_finish(&callback, secure(&started.binding), None, &device()).await.unwrap().finished;
    assert_eq!(refused(&again), Refusal::Expired, "refused once, it's gone");

    // On HTTPS, the binding is the `__Host-` cookie's alone: a plain one,
    // which another site on the domain could set, doesn't stand in.
    let started = s.accounts.sso_start(s.provider, Start::SignIn { device: &device() }, None, false).await.unwrap();
    let state = started.address.split("state=").nth(1).unwrap().to_owned();
    let callback = Callback { params: vec![("state".into(), state)] };
    let planted = Binding { secure: None, plain: Some(&started.binding) };
    let answered = s.accounts.sso_finish(&callback, planted, None, &device()).await.unwrap();
    assert_eq!(refused(&answered.finished), Refusal::Refused, "a plain cookie");

    // A flow lasts 10 minutes.
    let started = s.accounts.sso_start(s.provider, Start::SignIn { device: &device() }, None, false).await.unwrap();
    let state = started.address.split("state=").nth(1).unwrap().to_owned();
    s.clock.advance(Duration::from_secs(11 * 60));
    let callback = Callback { params: vec![("state".into(), state)] };
    let late = s.accounts.sso_finish(&callback, secure(&started.binding), None, &device()).await.unwrap().finished;
    assert_eq!(refused(&late), Refusal::Expired);
}

#[tokio::test]
async fn the_providers_own_no_comes_back_as_denied() {
    let s = setup().await;
    let (finished, _) = s.through(Start::SignIn { device: &device() }, Err(KindError::Denied), None).await;
    assert_eq!(refused(&finished), Refusal::Denied);
    let (finished, _) =
        s.through(Start::SignIn { device: &device() }, Err(KindError::Refused("bad nonce".into())), None).await;
    assert_eq!(refused(&finished), Refusal::Refused);
}

#[tokio::test]
async fn a_group_grants_administration_for_four_hours_confirmed_only_through_the_provider() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    s.admin_group("bosh-admins").await;
    let now = || 1_795_000_000_000_i64;
    let mut fresh = identity("sub-6", "ada", &["bosh-admins"]);
    fresh.auth_time = Some(now());
    let finished = s.sign_in(fresh.clone()).await;
    let ada = s.viewer(&finished).await;
    assert_eq!(ada.role, Role::Administrator);
    assert!(ada.granted && ada.confirmed, "a sign-in just now confirms");
    let account = s.accounts.account(&s.owner, ada.account).await.unwrap();
    assert_eq!(account.main().unwrap().role, Role::Member, "not a stored role");

    // Use doesn't extend it: 4 hours from when it was given.
    s.clock.advance(Duration::from_secs(3 * 60 * 60));
    let ada_token = token(&finished);
    let viewer = s.accounts.session(&ada_token).await.unwrap().unwrap();
    s.accounts.administration(&viewer).await.unwrap();
    s.clock.advance(Duration::from_secs(60 * 60 + 1));
    let lapsed = s.accounts.session(&ada_token).await.unwrap().unwrap();
    assert_eq!(lapsed.role, Role::Member, "the grant lapsed");
    assert!(!lapsed.confirmed);

    // Confirming through the provider gives it again, when it says she's in the group.
    let mut again = fresh.clone();
    again.auth_time = Some(now() + 4 * 60 * 60 * 1000 + 1000);
    let (finished, _) = s.through(Start::Confirm { viewer: &lapsed }, Ok(again.clone()), Some(&ada_token)).await;
    assert!(matches!(finished, Finished::Confirmed { .. }), "{finished:?}");
    let confirmed = s.accounts.session(&ada_token).await.unwrap().unwrap();
    assert!(confirmed.granted && confirmed.confirmed);

    // When the provider says she left, it ends at once.
    let mut left = again.clone();
    left.groups.clear();
    s.sign_in(left).await;
    let after = s.accounts.session(&ada_token).await.unwrap().unwrap();
    assert_eq!(after.role, Role::Member);

    // Back in the group: a password never confirms her, nor renews the grant.
    let mut back = fresh.clone();
    back.auth_time = None;
    s.sign_in(back).await;
    s.accounts.set_password(&s.owner, ada.account, PASSWORD).await.unwrap();
    let signed_in = s.accounts.sign_in("ada", PASSWORD, &device()).await.unwrap();
    assert_eq!(signed_in.me.role, Role::Administrator);
    let viewer = s.accounts.session(signed_in.token.expose()).await.unwrap().unwrap();
    assert!(viewer.granted && !viewer.confirmed);
    let err = s.accounts.confirm(&viewer, PASSWORD, None, &device(), false).await.unwrap_err();
    assert!(matches!(err, AccountsError::Forbidden(Forbid::ConfirmThroughProvider)));
}

#[tokio::test]
async fn a_grant_is_the_owners_to_manage_and_turning_the_provider_off_ends_it() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    s.admin_group("bosh-admins").await;
    let mut fresh = identity("sub-20", "ada", &["bosh-admins"]);
    fresh.auth_time = Some(1_795_000_000_000);
    let signed_in = s.sign_in(fresh).await;
    let ada = s.viewer(&signed_in).await;
    let mut other = identity("sub-21", "bea", &["bosh-admins"]);
    other.auth_time = Some(1_795_000_000_000);
    let bea = s.viewer(&s.sign_in(other).await).await;
    assert!(ada.confirmed && bea.granted);

    // Another administrator doesn't manage an account the group makes one.
    let err = s.accounts.set_password(&ada, bea.account, PASSWORD).await.unwrap_err();
    assert!(matches!(err, AccountsError::Forbidden(Forbid::OwnerOnly)), "{err:?}");
    let account = s.accounts.account(&s.owner, bea.account).await.unwrap();
    assert!(account.granted_admin && account.sessions_seen);
    let audience = s.accounts.activity_audience(bea.profile).await.unwrap();
    assert!(audience.guarded.is_some(), "her sessions in Activity are the owner's to see");

    // Off, then on again: the grants don't come back before the provider answers.
    for enabled in [false, true] {
        let change = ProviderChange { enabled: Some(enabled), ..ProviderChange::default() };
        s.accounts.change_sign_in_provider(&s.owner, s.provider, change).await.unwrap();
    }
    let after = s.accounts.session(&token(&signed_in)).await.unwrap().unwrap();
    assert_eq!(after.role, Role::Member);
}

#[tokio::test]
async fn sign_ins_started_from_one_address_are_limited() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let here = device();
    let start = || s.accounts.sso_start(s.provider, Start::SignIn { device: &here }, None, false);
    for _ in 0..30 {
        start().await.unwrap();
    }
    assert!(matches!(start().await.unwrap_err(), AccountsError::TooManyAttempts { .. }));
    // Another address isn't held up, nor this computer's (a proxy everyone
    // would share).
    for address in ["192.168.1.3", "127.0.0.1"] {
        let elsewhere = Device {
            user_agent: "Firefox".into(),
            address: Some(address.parse().unwrap()),
            path_home: None,
            address_outside: true,
        };
        s.accounts.sso_start(s.provider, Start::SignIn { device: &elsewhere }, None, false).await.unwrap();
    }
    // A start that doesn't ask the provider isn't counted.
    let unlucky = Device {
        user_agent: "Firefox".into(),
        address: Some("192.168.1.4".parse().unwrap()),
        path_home: None,
        address_outside: true,
    };
    let off = ProviderChange { enabled: Some(false), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, s.provider, off).await.unwrap();
    for _ in 0..31 {
        let err = s.accounts.sso_start(s.provider, Start::SignIn { device: &unlucky }, None, false).await.unwrap_err();
        assert!(matches!(err, AccountsError::Conflict(Clash::ProviderOff)), "{err:?}");
    }
}

#[tokio::test]
async fn confirming_needs_a_sign_in_just_now_by_the_linked_identity() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let finished = s.sign_in(identity("sub-7", "bo", &[])).await;
    let bo_token = token(&finished);
    let bo = s.viewer(&finished).await;
    assert!(!bo.confirmed, "no auth_time: it doesn't confirm");
    let (finished, _) =
        s.through(Start::Confirm { viewer: &bo }, Ok(identity("sub-7", "bo", &[])), Some(&bo_token)).await;
    assert_eq!(refused(&finished), Refusal::NotFresh);
    let mut other = identity("sub-8", "cy", &[]);
    other.auth_time = Some(1_795_000_000_000);
    let (finished, _) = s.through(Start::Confirm { viewer: &bo }, Ok(other), Some(&bo_token)).await;
    assert_eq!(refused(&finished), Refusal::NotThisAccount);
    assert!(s.fake.asked.lock().unwrap().last().unwrap().fresh, "max_age=0 asked");
}

#[tokio::test]
async fn the_owner_is_never_changed_by_a_group() {
    let s = setup().await;
    let owner_token = s.accounts.sign_in("owner", PASSWORD, &device()).await.unwrap().token.expose().to_owned();
    let owner = s.accounts.session(&owner_token).await.unwrap().unwrap();
    let (finished, _) =
        s.through(Start::Link { viewer: &owner }, Ok(identity("sub-o", "owner", &[])), Some(&owner_token)).await;
    assert!(matches!(finished, Finished::Linked { .. }));
    s.admin_group("bosh-admins").await;
    let viewer = s.viewer(&s.sign_in(identity("sub-o", "owner", &[])).await).await;
    assert_eq!(viewer.role, Role::Owner);
    assert!(!viewer.granted);
}

#[tokio::test]
async fn the_only_way_in_cant_be_unlinked_and_unlinking_can_sign_its_sessions_out() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let first = s.sign_in(identity("sub-9", "dee", &[])).await;
    let second = s.sign_in(identity("sub-9", "dee", &[])).await;
    let dee = s.viewer(&first).await;
    let err = s.accounts.unlink(&s.owner, dee.account, s.provider, true).await.unwrap_err();
    assert!(matches!(err, AccountsError::Conflict(Clash::OnlyWayIn)));
    let links = s.accounts.account_links(&s.owner, dee.account).await.unwrap();
    assert!(!links[0].can_unlink);
    assert_eq!(links[0].sessions, 2);

    // With a password, it can: the browsers it signed in end with it.
    s.accounts.set_password(&s.owner, dee.account, PASSWORD).await.unwrap();
    // Setting a password for someone else signed them out already; sign in again.
    let third = s.sign_in(identity("sub-9", "dee", &[])).await;
    let told = s.accounts.sign_ins_ended();
    let ended = s.accounts.unlink(&s.owner, dee.account, s.provider, true).await.unwrap();
    assert_eq!(ended, 1);
    assert!(told.has_changed().unwrap(), "what they play ends too");
    assert!(s.accounts.session(&token(&third)).await.unwrap().is_none());
    assert!(s.accounts.session(&token(&second)).await.unwrap().is_none());
    // Unlinked, the identity is a stranger again: with accounts for
    // anyone it gets a new account, never dee's.
    let stranger = s.viewer(&s.sign_in(identity("sub-9", "dee", &[])).await).await;
    assert_ne!(stranger.account, dee.account);
}

#[tokio::test]
async fn a_passwordless_account_sets_a_password_after_the_provider_confirms_it() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let mut fresh = identity("sub-10", "eve", &[]);
    fresh.auth_time = Some(1_795_000_000_000);
    let eve = s.viewer(&s.sign_in(fresh).await).await;
    assert!(eve.confirmed);
    s.accounts.change_password(&eve, "", None, "a new long password", false, &device()).await.unwrap();
    assert!(s.accounts.own_sign_in(&eve).await.unwrap().password);
}

#[tokio::test]
async fn a_passwordless_account_approves_quick_connect_for_its_apps() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let gus = s.viewer(&s.sign_in(identity("sub-12", "gus", &[])).await).await;
    assert!(!s.accounts.own_sign_in(&gus).await.unwrap().password);
    let app = accounts::AppDevice {
        app: "Swiftfin".into(),
        device: "Living room".into(),
        device_id: "atv-1".into(),
        version: "1.3".into(),
    };
    let started = s.accounts.start_quick_connect(&app, device().address, None).await.unwrap();
    let request = s.accounts.look_up_quick_connect(&gus, &started.code).await.unwrap().id;
    let me = s.accounts.approve_quick_connect(&gus, request, &started.code, gus.profile, None).await.unwrap();
    assert_eq!(me.profile, gus.profile);
    let signed_in = s.accounts.quick_connect_sign_in(started.secret.expose(), "atv-1").await.unwrap();
    assert_eq!(signed_in.me.profile, gus.profile);
}

#[tokio::test]
async fn a_passwordless_account_cant_be_given_ownership() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let fin = s.viewer(&s.sign_in(identity("sub-11", "fin", &[])).await).await;
    s.accounts.set_role(&s.owner, fin.profile, Role::Administrator).await.unwrap();
    let err = s.accounts.hand_over(&s.owner, fin.profile, PASSWORD, None, &device()).await.unwrap_err();
    assert!(matches!(err, AccountsError::Conflict(Clash::NoPassword)));
}

/// The provider's form, as Check and save sends it.
fn form(issuer: &str, unlink: bool, secret: Option<&str>) -> ProviderForm {
    ProviderForm {
        kind: "oidc".into(),
        name: "Authentik".into(),
        address: "https://bosh.example".into(),
        settings: serde_json::json!({ "issuer": issuer, "client_id": "bosh" }),
        secret: secret.map(|s| zeroize::Zeroizing::new(s.to_owned())),
        unlink,
    }
}

#[tokio::test]
async fn a_new_issuer_unlinks_everyone_once_the_owner_agrees() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    s.sign_in(identity("sub-12", "gus", &[])).await;
    // A new secret or client keeps the links; the secret kept is the old one.
    let kept = s.accounts.save_sign_in_provider(&s.owner, form("https://idp.example", false, None)).await.unwrap();
    assert_eq!((kept.id, kept.linked), (s.provider, 1));
    // Another issuer never gets the old secret: it needs its own.
    let err = s.accounts.save_sign_in_provider(&s.owner, form("https://new.example", true, None)).await.unwrap_err();
    assert!(matches!(err, AccountsError::Invalid { field: "secret", why: Refused::NewIssuerSecret }), "{err:?}");
    let new_secret = Some("n3w-secret");
    let err =
        s.accounts.save_sign_in_provider(&s.owner, form("https://new.example", false, new_secret)).await.unwrap_err();
    assert!(matches!(err, AccountsError::Conflict(Clash::IssuerChange)));
    let err =
        s.accounts.save_sign_in_provider(&s.owner, form("https://down.example", true, new_secret)).await.unwrap_err();
    assert!(matches!(err, AccountsError::Provider(KindError::Unreachable(_))), "saved only when it answers");
    let new = s.accounts.save_sign_in_provider(&s.owner, form("https://new.example", true, new_secret)).await.unwrap();
    assert_ne!(new.id, s.provider);
    assert_eq!(new.linked, 0);
    assert!(new.has_secret);
    assert_eq!(new.new_accounts, NewAccounts::Anyone, "the choices stay");
}

#[tokio::test]
async fn a_new_issuer_is_asked_about_only_once_nothing_else_is_wrong_with_the_form() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    s.sign_in(identity("sub-12", "gus", &[])).await;
    let secret = Some("n3w-secret");
    let good = || form("https://new.example", false, secret);
    let save = async |form| s.accounts.save_sign_in_provider(&s.owner, form).await.unwrap_err();
    let err = save(ProviderForm { name: " ".into(), ..good() }).await;
    assert!(matches!(err, AccountsError::Invalid { field: "name", .. }), "{err:?}");
    let err = save(ProviderForm { address: "bosh.example".into(), ..good() }).await;
    assert!(matches!(err, AccountsError::Invalid { field: "address", .. }), "{err:?}");
    let err = save(ProviderForm { settings: serde_json::json!({ "client_id": "bosh" }), ..good() }).await;
    assert!(matches!(err, AccountsError::Provider(KindError::Setting("issuer"))), "{err:?}");
    let err = save(form("https://down.example", false, secret)).await;
    assert!(matches!(err, AccountsError::Provider(KindError::Unreachable(_))), "{err:?}");
    let err = save(form("https://unsuitable.example", false, secret)).await;
    assert!(matches!(err, AccountsError::Provider(KindError::Refused(_))), "{err:?}");
    let err = save(form("https://new.example", false, None)).await;
    assert!(matches!(err, AccountsError::Invalid { field: "secret", why: Refused::NewIssuerSecret }), "{err:?}");
    let err = save(good()).await;
    assert!(matches!(err, AccountsError::Conflict(Clash::IssuerChange)), "{err:?}");
    // Asked, nobody is unlinked yet.
    assert_eq!(s.accounts.sign_in_provider(&s.owner, "oidc").await.unwrap().unwrap().linked, 1);
}

#[tokio::test]
async fn only_the_owner_sets_a_provider_up() {
    let s = setup().await;
    let make = s.accounts.make_account(&s.owner, "hal", PASSWORD, None).await.unwrap();
    s.accounts.set_role(&s.owner, make.main().unwrap().id, Role::Administrator).await.unwrap();
    s.accounts.sign_in("hal", PASSWORD, &device()).await.ok();
    // An administrator sees it and can't change it.
    let as_admin =
        SessionViewer { account: make.id, profile: make.main().unwrap().id, role: Role::Administrator, ..s.owner };
    assert!(s.accounts.sign_in_provider(&as_admin, "oidc").await.unwrap().is_some());
    let err = s.accounts.remove_sign_in_provider(&as_admin, s.provider).await.unwrap_err();
    assert!(matches!(err, AccountsError::Forbidden(Forbid::OwnerOnly)));
    let err = s.accounts.sso_start(s.provider, Start::Try { viewer: &as_admin }, None, false).await.unwrap_err();
    assert!(matches!(err, AccountsError::Forbidden(Forbid::OwnerOnly)));
}

#[tokio::test]
async fn a_try_links_makes_and_signs_in_nothing() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Group, Some("bosh-users"), false).await.unwrap();
    s.admin_group("bosh-admins").await;
    let (finished, _) = s
        .through(Start::Try { viewer: &s.owner }, Ok(identity("sub-13", "ivy", &["bosh-users", "bosh-admins"])), None)
        .await;
    assert_eq!(refused(&finished), Refusal::Refused, "the try belongs to the owner's session");
    let owner_token = s.accounts.sign_in("owner", PASSWORD, &device()).await.unwrap().token.expose().to_owned();
    let owner = s.accounts.session(&owner_token).await.unwrap().unwrap();
    let (finished, _) = s
        .through(
            Start::Try { viewer: &owner },
            Ok(identity("sub-13", "ivy", &["bosh-users", "bosh-admins"])),
            Some(&owner_token),
        )
        .await;
    assert!(matches!(finished, Finished::Tried { .. }));
    let tried = s.accounts.sso_tried(&owner).unwrap();
    assert!(tried.administrator && tried.would_make_account && tried.linked_to.is_none());
    assert_eq!(tried.groups, ["bosh-users", "bosh-admins"]);
    assert!(s.accounts.sso_tried(&owner).is_none(), "read once");
    assert_eq!(s.accounts.accounts(&s.owner).await.unwrap().len(), 1, "nothing made");
}

#[tokio::test]
async fn off_keeps_the_links_and_signs_nobody_in_and_removing_unlinks() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    s.sign_in(identity("sub-14", "jay", &[])).await;
    let change = ProviderChange { enabled: Some(false), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, s.provider, change).await.unwrap();
    let err = s.accounts.sso_start(s.provider, Start::SignIn { device: &device() }, None, false).await.unwrap_err();
    assert!(matches!(err, AccountsError::Conflict(Clash::ProviderOff)));
    assert!(s.accounts.sign_in_ways().await.unwrap().is_empty());
    let view = s.accounts.sign_in_provider(&s.owner, "oidc").await.unwrap().unwrap();
    assert_eq!((view.linked, view.without_password.as_slice()), (1, &["jay".to_owned()][..]));
    // A password, or a passkey that works, is another way in.
    let only = async || s.accounts.only_way_in_for("oidc", true).await.unwrap().used;
    assert_eq!(only().await, ["jay"]);
    s.tamper(
        "UPDATE sign_in_settings SET passkeys_rp_id = 'bosh.example';
         INSERT INTO passkeys (id, account_id, credential_id, credential, rp_id, name, added)
         SELECT x'01', id, x'01', '{}', 'elsewhere.example', 'Phone', 0 FROM accounts WHERE name = 'jay'",
    )
    .await;
    assert_eq!(only().await, ["jay"], "a passkey made at another address doesn't work");
    s.tamper("UPDATE passkeys SET rp_id = 'bosh.example'").await;
    assert!(only().await.is_empty());
    s.accounts.remove_sign_in_provider(&s.owner, s.provider).await.unwrap();
    assert!(s.accounts.sign_in_provider(&s.owner, "oidc").await.unwrap().is_none());
}

#[tokio::test]
async fn signing_out_at_the_provider_is_a_setting_and_its_hint_is_kept_sealed_only_while_on() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let off = token(&s.sign_in(identity("sub-15", "kai", &[])).await);
    assert_eq!(s.accounts.sso_sign_out_address(&off).await.unwrap(), None, "off by default");
    assert!(s.hints_kept().await.is_empty(), "no hint kept while it's off");

    let change = ProviderChange { sign_out_there: Some(true), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, s.provider, change).await.unwrap();
    let address = s.accounts.sso_sign_out_address(&off).await.unwrap().unwrap();
    assert!(address.contains("hint=&"), "a session from while it was off has no hint: {address}");

    let on = token(&s.sign_in(identity("sub-15", "kai", &[])).await);
    let address = s.accounts.sso_sign_out_address(&on).await.unwrap().unwrap();
    assert!(address.contains("hint=id.token.hint"), "with the ID token as the hint");
    assert!(address.ends_with("back=https://bosh.example/sign-in"), "{address}");
    let kept = s.hints_kept().await;
    assert_eq!(kept.len(), 1);
    assert!(!kept[0].windows(b"id.token.hint".len()).any(|w| w == b"id.token.hint"), "never in the clear");

    let change = ProviderChange { sign_out_there: Some(false), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, s.provider, change).await.unwrap();
    assert!(s.hints_kept().await.is_empty(), "turned off, the hints go");
}

#[tokio::test]
async fn a_sign_out_hint_is_bound_to_its_session_renewed_by_confirming_and_goes_with_the_link() {
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let before = s.sign_in(identity("sub-16", "lee", &[])).await;
    let change = ProviderChange { sign_out_there: Some(true), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, s.provider, change).await.unwrap();
    let after = token(&s.sign_in(identity("sub-16", "lee", &[])).await);

    // Copied to another session's row, a hint doesn't open there.
    s.tamper(
        "UPDATE sessions SET (sign_out_hint_nonce, sign_out_hint_sealed) =
            (SELECT sign_out_hint_nonce, sign_out_hint_sealed FROM sessions WHERE sign_out_hint_sealed IS NOT NULL)
         WHERE sign_out_hint_sealed IS NULL AND link_id IS NOT NULL",
    )
    .await;
    let address = s.accounts.sso_sign_out_address(&token(&before)).await.unwrap().unwrap();
    assert!(address.contains("hint=&"), "{address}");

    // Confirming through the provider keeps its newer ID token.
    let mut fresh = identity("sub-16", "lee", &[]);
    fresh.auth_time = Some(1_795_000_000_000);
    fresh.sign_out_hint = Some("newer.id.token".into());
    let viewer = s.viewer(&before).await;
    let (finished, _) = s.through(Start::Confirm { viewer: &viewer }, Ok(fresh), Some(&token(&before))).await;
    assert!(matches!(finished, Finished::Confirmed { .. }), "{finished:?}");
    let address = s.accounts.sso_sign_out_address(&token(&before)).await.unwrap().unwrap();
    assert!(address.contains("hint=newer.id.token"), "{address}");
    let address = s.accounts.sso_sign_out_address(&after).await.unwrap().unwrap();
    assert!(address.contains("hint=id.token.hint"), "the other session's own: {address}");

    // A session it didn't sign in keeps no hint from confirming through it.
    s.accounts.set_password(&s.owner, viewer.account, PASSWORD).await.unwrap();
    let password = s.accounts.sign_in("lee", PASSWORD, &device()).await.unwrap().token.expose().to_owned();
    let viewer = s.accounts.session(&password).await.unwrap().unwrap();
    let mut fresh = identity("sub-16", "lee", &[]);
    fresh.auth_time = Some(1_795_000_000_000);
    let (finished, _) = s.through(Start::Confirm { viewer: &viewer }, Ok(fresh), Some(&password)).await;
    assert!(matches!(finished, Finished::Confirmed { .. }), "{finished:?}");
    assert!(s.hints_kept().await.is_empty(), "the password's session keeps none");
    let after = token(&s.sign_in(identity("sub-16", "lee", &[])).await);
    assert_eq!(s.hints_kept().await.len(), 1);
    let address = s.accounts.sso_sign_out_address(&after).await.unwrap().unwrap();
    assert!(address.contains("hint=id.token.hint"), "{address}");

    // The link gone (unlinked, the provider removed, a new issuer), the
    // session can't sign out there: its hint goes too.
    s.tamper("DELETE FROM sign_in_links").await;
    assert!(s.hints_kept().await.is_empty());
}

#[tokio::test]
async fn only_a_fresh_email_trip_grants_one_change() {
    use accounts::email::{Change, Proof};
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let mut who = identity("sub-7", "bo", &[]);
    who.auth_time = Some(1_795_000_000_000);
    let signed = s.sign_in(who.clone()).await;
    let bo = s.viewer(&signed).await;
    let change = || s.accounts.change_email(&bo, Change::Set("bo@example.com"), Proof::Provider, None);
    assert!(change().await.is_err());
    let session = token(&signed);
    let (answer, _) = s.through(Start::Confirm { viewer: &bo }, Ok(who.clone()), Some(&session)).await;
    assert!(matches!(answer, Finished::Confirmed { .. }));
    assert!(change().await.is_err());
    let (answer, _) = s.through(Start::Email { viewer: &bo }, Ok(who), Some(&session)).await;
    assert!(matches!(answer, Finished::Confirmed { .. }));
    change().await.unwrap();
    assert!(change().await.is_err());
}

#[tokio::test]
async fn a_new_password_or_unlinking_takes_back_an_email_trip() {
    use accounts::email::{Change, Proof};
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let mut who = identity("sub-7", "bo", &[]);
    who.auth_time = Some(1_795_000_000_000);
    let signed = s.sign_in(who.clone()).await;
    let (bo, session) = (s.viewer(&signed).await, token(&signed));
    let elsewhere = s.sign_in(who.clone()).await;
    let other = s.viewer(&elsewhere).await;
    let change = || s.accounts.change_email(&bo, Change::Set("bo@example.com"), Proof::Provider, None);

    s.through(Start::Email { viewer: &bo }, Ok(who.clone()), Some(&session)).await;
    s.accounts.change_password(&other, "", None, PASSWORD, false, &device()).await.unwrap();
    assert!(matches!(change().await, Err(AccountsError::Forbidden(_))));

    s.through(Start::Email { viewer: &bo }, Ok(who), Some(&session)).await;
    s.accounts.unlink(&other, other.account, s.provider, false).await.unwrap();
    assert!(matches!(change().await, Err(AccountsError::Forbidden(_))));
    assert!(other.confirmed && !s.viewer(&elsewhere).await.confirmed, "administration too");
}

#[tokio::test]
async fn making_an_account_remembers_its_device_without_an_alert() {
    use accounts::invitations::JoinProfile;
    let s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    // How many sign-ins the account was told of, and devices it knows.
    let known = |profile: Uuid| {
        let db = s.db.clone();
        async move {
            sqlx::query_as::<_, (i64, i64)>(
                "SELECT (SELECT count(*) FROM notification_events WHERE kind = 'security' AND profile = ?1),
                        (SELECT count(*) FROM sign_in_devices WHERE account = p.account_id)
                 FROM profiles p WHERE p.id = ?1",
            )
            .bind(profile)
            .fetch_one(db.read())
            .await
            .unwrap()
        }
    };
    assert_eq!(known(s.owner.profile).await, (0, 1), "setup");

    let code = s.invite().await;
    let signed = s.accounts.accept_invitation(&code, "ana", PASSWORD, JoinProfile::default(), &device(), None).await;
    let ana = signed.unwrap();
    assert_eq!(known(ana.me.profile).await, (0, 1), "an invitation");
    let same = Device { user_agent: accounts::UserAgent::new("Firefox", Some(ana.token.browser_marker())), ..device() };
    s.accounts.sign_in("ana", PASSWORD, &same).await.unwrap();
    assert_eq!(known(ana.me.profile).await, (0, 1), "the same browser");
    s.accounts.sign_in("ana", PASSWORD, &device()).await.unwrap();
    assert_eq!(known(ana.me.profile).await, (1, 2), "another");

    let code = s.invite().await;
    let start = Start::Invitation { code: &code, device: &device() };
    let (_, binding) = s.through(start, Ok(identity("sub-2", "priya", &[])), None).await;
    let priya = s.accounts.sso_join(secure(&binding), "priya", JoinProfile::default(), &device()).await.unwrap();
    assert_eq!(known(priya.me.profile).await, (0, 1), "an invitation through the provider");

    let made = s.viewer(&s.sign_in(identity("sub-9", "kim", &[])).await).await;
    assert_eq!(known(made.profile).await, (0, 1), "a first sign-in through the provider");
    s.sign_in(identity("sub-9", "kim", &[])).await;
    assert_eq!(known(made.profile).await, (1, 2), "the next, in another browser");

    // Made by an administrator: whoever signs in first is news.
    s.accounts.make_account(&s.owner, "lou", PASSWORD, None).await.unwrap();
    let lou = s.accounts.sign_in("lou", PASSWORD, &device()).await.unwrap();
    assert_eq!(known(lou.me.profile).await, (1, 1), "made by an administrator");
}
