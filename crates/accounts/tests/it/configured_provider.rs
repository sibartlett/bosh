//! The single sign-on provider from the server's environment
//! (accounts.md#from-the-environment): used instead of Settings' own, whose
//! links and settings are there again without it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use accounts::invitations::JoinProfile;
use accounts::passkeys::Follow;
use accounts::sso::{
    ConfiguredProvider, Finished, KindError, NewAccounts, ProviderChange, ProviderForm, ProviderView, Start,
};
use accounts::two_step::SignInSettingsChange;
use accounts::{AccountsError, Clash, Role};
use uuid::Uuid;

use crate::sso::{PASSWORD, Setup, device, identity, setup};

const BOSH: &str = "https://bosh.example";

fn provider(issuer: &str) -> ConfiguredProvider {
    ConfiguredProvider {
        kind: "oidc",
        name: "Keycloak".into(),
        settings: serde_json::json!({ "issuer": issuer, "client_id": "from-the-environment" }),
        secret: zeroize::Zeroizing::new("s3cret".into()),
    }
}

impl Setup {
    /// A start with `issuer` in the environment, or none: the provider in
    /// use after it, which the rest of the test goes through.
    async fn started_with(&mut self, issuer: Option<&str>) -> ProviderView {
        self.accounts.use_configured_provider(issuer.map(provider)).await.unwrap();
        self.accounts.boshs_address(Some(BOSH), Follow::Started).await;
        let view = self.view().await;
        self.provider = view.id;
        view
    }

    /// A sign-in the provider turned the client down at.
    async fn turned_down(&self) {
        let answer = Err(KindError::TurnedDown("invalid_client".into()));
        assert!(!signed_in(&self.through(Start::SignIn { device: &device() }, answer, None).await.0));
    }

    async fn view(&self) -> ProviderView {
        self.accounts.sign_in_provider(&self.owner, "oidc").await.unwrap().unwrap()
    }

    /// Who can't sign in, as the provider they're linked to isn't used.
    async fn stranded(&self) -> Vec<String> {
        self.accounts.only_way_in_for("oidc", true).await.unwrap().unused
    }

    async fn ways(&self) -> Vec<(Uuid, String, String)> {
        let ways = self.accounts.sign_in_ways().await.unwrap();
        ways.into_iter().map(|w| (w.provider, w.name, w.address)).collect()
    }
}

fn signed_in(finished: &Finished) -> bool {
    matches!(finished, Finished::SignedIn { .. })
}

#[tokio::test]
async fn another_issuer_leaves_the_saved_ones_links_unused_and_never_deletes_them() {
    let mut s = setup().await;
    let saved = s.provider;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    s.admin_group("admins").await;
    let mia = s.viewer(&s.sign_in(identity("sub-1", "mia", &["admins"])).await).await;
    assert_eq!(mia.role, Role::Administrator);

    let set = s.started_with(Some("https://new.example")).await;
    assert_ne!(set.id, saved);
    assert!(set.configured && set.enabled && set.has_secret);
    assert_eq!((set.name.as_str(), set.address.as_str(), set.linked), ("Keycloak", BOSH, 0));
    assert_eq!(s.stranded().await, ["mia"]);
    assert_eq!((set.new_accounts, set.admin_group), (NewAccounts::Nobody, None), "chosen for the other provider");
    assert_eq!(s.ways().await, [(set.id, "Keycloak".into(), BOSH.into())]);
    let old = s.accounts.sso_start(saved, Start::SignIn { device: &device() }, None, false).await;
    assert!(matches!(old, Err(AccountsError::NotFound)));
    // The same subject at another provider is someone else.
    assert!(!signed_in(&s.sign_in(identity("sub-1", "mia", &[])).await));
    assert!(s.accounts.account_links(&s.owner, mia.account).await.unwrap().is_empty());
    let role = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM admin_grants").fetch_one(s.db.read()).await.unwrap();
    assert_eq!(role, 0, "its group grants nothing now");

    // Someone joins through the new one.
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    assert!(signed_in(&s.sign_in(identity("sub-2", "leo", &[])).await));

    // Without the variables, it's as Settings had it.
    let back = s.started_with(None).await;
    assert_eq!((back.id, back.name.as_str(), back.linked), (saved, "Authentik", 1));
    assert_eq!((back.new_accounts, back.admin_group.as_deref()), (NewAccounts::Anyone, Some("admins")));
    assert!(!back.configured);
    assert_eq!(s.stranded().await, ["leo"]);
    // Another way in counts only while it's on.
    s.tamper(
        "INSERT INTO sign_in_providers (id, kind, name, settings, address, created, enabled)
         VALUES (x'01', 'tailscale', 'Tailscale', '{}', '', 0, 0);
         INSERT INTO sign_in_links (id, account_id, provider_id, subject, name, created)
         SELECT x'02', id, x'01', 'leo', 'leo', 0 FROM accounts WHERE name = 'leo'",
    )
    .await;
    assert_eq!(s.stranded().await, ["leo"]);
    s.tamper("UPDATE sign_in_providers SET enabled = 1 WHERE id = x'01'").await;
    assert!(s.stranded().await.is_empty());
    let without_tailscale = s.accounts.only_way_in_for("oidc", false).await.unwrap();
    assert_eq!(without_tailscale.unused, ["leo"], "on, but it signs nobody in");
    s.tamper("DELETE FROM sign_in_providers WHERE id = x'01'").await;
    assert_eq!(s.viewer(&s.sign_in(identity("sub-1", "mia", &[])).await).await.account, mia.account);

    // And with them again, the links made meanwhile are there.
    let again = s.started_with(Some("https://new.example")).await;
    assert_eq!((again.id, again.linked), (set.id, 1));
    assert!(signed_in(&s.sign_in(identity("sub-2", "leo", &[])).await));
}

#[tokio::test]
async fn the_saved_issuer_keeps_its_links_and_gets_its_own_settings_back() {
    let mut s = setup().await;
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    let saved = s.provider;
    s.sign_in(identity("sub-1", "mia", &[])).await;
    // The environment's secret is the one used, not the one saved.
    s.tamper("UPDATE sign_in_providers SET secret_sealed = x'00'").await;
    let set = s.started_with(Some("https://idp.example/")).await;
    assert_eq!((set.id, set.linked), (saved, 1));
    assert!(s.stranded().await.is_empty());
    assert_eq!((set.name.as_str(), &set.settings["client_id"]), ("Keycloak", &"from-the-environment".into()));
    let mia = s.viewer(&s.sign_in(identity("sub-1", "mia", &[])).await).await;
    let links = s.accounts.account_links(&s.owner, mia.account).await.unwrap();
    assert_eq!(links[0].provider_name, "Keycloak");

    let back = s.started_with(None).await;
    assert_eq!((back.name.as_str(), &back.settings["client_id"]), ("Authentik", &"bosh".into()));
    let start = s.accounts.sso_start(saved, Start::SignIn { device: &device() }, None, false).await;
    assert!(matches!(start, Err(AccountsError::Provider(_))), "Settings' secret again, which can't be opened");
}

#[tokio::test]
async fn settings_cant_change_it_but_for_the_sign_in_choices() {
    let mut s = setup().await;
    let form = |issuer: &str| ProviderForm {
        kind: "oidc".into(),
        name: "Authelia".into(),
        address: BOSH.into(),
        settings: serde_json::json!({ "issuer": issuer, "client_id": "bosh" }),
        secret: Some(zeroize::Zeroizing::new("s3cret".into())),
        unlink: true,
    };
    let set = s.started_with(Some("https://new.example")).await;
    let refused = s.accounts.save_sign_in_provider(&s.owner, form("https://idp.example")).await.unwrap_err();
    assert!(matches!(refused, AccountsError::Conflict(Clash::SetByEnvironment)));
    let refused = s.accounts.remove_sign_in_provider(&s.owner, set.id).await.unwrap_err();
    assert!(matches!(refused, AccountsError::Conflict(Clash::SetByEnvironment)));
    let off = ProviderChange { enabled: Some(false), ..ProviderChange::default() };
    assert!(!s.accounts.change_sign_in_provider(&s.owner, set.id, off).await.unwrap().enabled);
    assert!(!s.started_with(Some("https://new.example")).await.enabled, "a start leaves it off");

    // Saved in Settings once the variables are gone, it keeps the links
    // made while they were set, and the one it replaces goes.
    let on = ProviderChange { enabled: Some(true), ..ProviderChange::default() };
    s.accounts.change_sign_in_provider(&s.owner, set.id, on).await.unwrap();
    s.new_accounts(NewAccounts::Anyone, None, true).await.unwrap();
    s.sign_in(identity("sub-2", "leo", &[])).await;
    s.started_with(None).await;
    let saved = s.accounts.save_sign_in_provider(&s.owner, form("https://new.example")).await.unwrap();
    assert_eq!((saved.id, saved.linked, saved.name.as_str()), (set.id, 1, "Authelia"));
    assert_eq!(s.started_with(None).await.id, set.id, "Settings' own now");
}

#[tokio::test]
async fn a_first_provider_from_the_environment_goes_when_its_taken_out() {
    let mut s = setup().await;
    s.accounts.remove_sign_in_provider(&s.owner, s.provider).await.unwrap();
    s.accounts.use_configured_provider(Some(provider("https://new.example"))).await.unwrap();
    // Bosh has no address yet, so there's nowhere to come back to.
    let set = s.view().await;
    assert_eq!((set.address.as_str(), set.redirect.as_str()), ("", ""));
    assert!(s.ways().await.is_empty());
    let start = s.accounts.sso_start(set.id, Start::Try { viewer: &s.owner }, None, false).await;
    assert!(matches!(start, Err(AccountsError::Conflict(Clash::ProviderOff))));
    s.accounts.boshs_address(Some(BOSH), Follow::Started).await;
    assert_eq!(s.ways().await.len(), 1);
    // Its last address does while Bosh has none.
    s.accounts.boshs_address(None, Follow::Started).await;
    assert_eq!(s.ways().await[0].2, BOSH);
    s.provider = set.id;

    s.accounts.use_configured_provider(None).await.unwrap();
    assert!(s.accounts.sign_in_provider(&s.owner, "oidc").await.unwrap().is_none());
    assert!(s.ways().await.is_empty());
}

#[tokio::test]
async fn password_sign_in_comes_back_when_the_links_go_unused() {
    let mut s = setup().await;
    let code = s.invite().await;
    let joined = s.accounts.accept_invitation(&code, "leo", PASSWORD, JoinProfile::default(), &device(), None).await;
    let token = joined.unwrap().token.expose().to_owned();
    let leo = s.accounts.session(&token).await.unwrap().unwrap();
    s.through(Start::Link { viewer: &leo }, Ok(identity("sub-2", "leo", &[])), Some(&token)).await;
    let off = SignInSettingsChange { password_sign_in: Some(false), ..SignInSettingsChange::default() };
    s.accounts.change_sign_in_settings(&s.owner, off).await.unwrap();
    s.started_with(None).await;
    assert!(!s.accounts.password_sign_in().await.unwrap(), "nothing changed");
    s.started_with(Some("https://new.example")).await;
    assert!(s.accounts.password_sign_in().await.unwrap());
}

#[tokio::test]
async fn one_that_doesnt_answer_only_shows_so() {
    let mut s = setup().await;
    let set = s.started_with(Some("https://down.example")).await;
    assert_eq!(set.state, None);
    assert!(!s.accounts.check_configured_provider().await, "asked again later");
    assert_eq!(s.view().await.state.unwrap().0.name(), "unreachable");
    let check = s.accounts.check_sign_in_provider(&s.owner, set.id).await;
    assert!(matches!(check, Err(AccountsError::Provider(_))));
    s.started_with(Some("https://new.example")).await;
    assert!(s.accounts.check_configured_provider().await);
    assert_eq!(s.view().await.state.unwrap().0.name(), "working");
    s.started_with(None).await;
    assert!(s.accounts.check_configured_provider().await, "none to check");
}

#[tokio::test]
async fn how_it_answered_is_said_until_the_next_start_and_never_of_settings_own() {
    let mut s = setup().await;
    s.started_with(Some("https://idp.example")).await;
    s.turned_down().await;
    assert_eq!(s.view().await.state.unwrap().0.name(), "turned_down");
    // A check doesn't use the client, so it can't say it's taken again.
    assert!(s.accounts.check_configured_provider().await);
    assert_eq!(s.view().await.state.unwrap().0.name(), "turned_down");
    // The next start may have brought the right secret.
    assert_eq!(s.started_with(Some("https://idp.example")).await.state, None);
    s.turned_down().await;
    let own = s.started_with(None).await;
    assert_eq!(own.state.unwrap().0.name(), "working", "as Settings' own answered");

    let set = s.started_with(Some("https://unsuitable.example")).await;
    assert!(!s.accounts.check_configured_provider().await);
    assert_eq!(s.view().await.state.unwrap().0.name(), "unsuitable");
    assert!(s.accounts.check_sign_in_provider(&s.owner, set.id).await.is_err());
}
