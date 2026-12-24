//! Finishing a sign-in through a provider, for every kind: the flow
//! checked, the identity the kind verified signed in, linked, confirmed,
//! tried or held for an invitation's sign-in name; automatic accounts;
//! administration by a provider's group; and refusals, each said and
//! logged (accounts.md#openid-connect).

use context::ms;
use uuid::Uuid;

use super::flows::{Binding, Flow, Purpose};
use super::{
    Callback, FRESH_WITHIN, GRANT_LASTS, KindError, KindProvider, NewAccounts, ProviderState, Tried, VerifiedIdentity,
    audit, redirect_address,
};
use crate::invitations::NewLink;
use crate::{
    Accounts, AccountsError, CONFIRMED_FOR, Clash, Device, InvitationLimits, NAME_AT_MOST, Role, SignedIn, check_name,
};

type Tx = sqlx::Transaction<'static, sqlx::Sqlite>;

/// Why a sign-in through a provider was refused: said on the page the
/// browser lands on (`sso=<code>`), and logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No flow waits for this answer: it took over 10 minutes, was used
    /// already, or the server restarted meanwhile. Start again.
    Expired,
    /// Something didn't check out: another browser's answer, a session
    /// that changed, an answer that failed a check.
    Refused,
    /// The provider's own rules said no, or the person canceled there.
    Denied,
    /// The provider can't be reached.
    Unreachable,
    /// The provider is off, or gone.
    Off,
    /// The identity isn't linked, and automatic accounts are for nobody.
    NotLinked,
    /// The identity isn't linked, nor in the group accounts are made for.
    NotInGroup,
    /// The identity is linked to another account here.
    Taken,
    /// The account has a link through this provider already.
    AlreadyLinked,
    /// The account it's linked to is disabled.
    Disabled,
    /// Confirming: the provider signed in someone this account isn't
    /// linked to.
    NotThisAccount,
    /// Confirming: the provider didn't sign the person in again just now,
    /// or doesn't say when it did.
    NotFresh,
    /// The invitation was used, withdrawn or expired meanwhile.
    InvitationGone,
}

impl Refusal {
    /// What a kind's error tells the person.
    pub fn of(err: &KindError) -> Self {
        match err {
            KindError::Denied => Self::Denied,
            KindError::Unreachable(_) | KindError::WrongIssuer | KindError::NotSecure => Self::Unreachable,
            KindError::Setting(_) | KindError::TurnedDown(_) | KindError::Refused(_) => Self::Refused,
        }
    }

    /// Its code, as the page's address carries it.
    pub fn code(self) -> &'static str {
        match self {
            Self::Expired => "expired",
            Self::Refused => "refused",
            Self::Denied => "denied",
            Self::Unreachable => "unreachable",
            Self::Off => "off",
            Self::NotLinked => "not_linked",
            Self::NotInGroup => "not_in_group",
            Self::Taken => "taken",
            Self::AlreadyLinked => "already_linked",
            Self::Disabled => "disabled",
            Self::NotThisAccount => "not_this_account",
            Self::NotFresh => "not_fresh",
            Self::InvitationGone => "invitation_gone",
        }
    }
}

/// How a sign-in through a provider ended: where the browser goes next.
#[derive(Debug)]
pub enum Finished {
    /// Signed in: the session's cookie goes with the answer.
    SignedIn {
        signed_in: SignedIn,
        return_to: String,
    },
    /// An invitation accepted through the provider: the person chooses a
    /// sign-in name next ([`Accounts::sso_join`]).
    Joining {
        return_to: String,
    },
    Linked {
        return_to: String,
    },
    Confirmed {
        return_to: String,
    },
    /// The owner's try: what it read waits for them ([`Accounts::sso_tried`]).
    Tried {
        return_to: String,
    },
    /// The account's two-step sign-in is on and the provider didn't say it
    /// took a second step of its own: the sign-in waits for Bosh's
    /// ([`Accounts::second_step`]).
    SecondStep {
        due: Box<crate::two_step::SecondStepDue>,
        return_to: String,
    },
    Refused {
        why: Refusal,
        return_to: String,
    },
}

/// How the callback answered, and whether the flow's saved address is
/// HTTPS (its cookies go `Secure`, by their `__Host-` names): none when
/// the answer named no flow that's still waiting.
#[derive(Debug)]
pub struct Answered {
    pub finished: Finished,
    pub https: Option<bool>,
}

/// Where the sign-in page is, for refusals of sign-ins.
const SIGN_IN_PAGE: &str = "/sign-in";

/// A link made or refreshed by a provider's answer.
pub(crate) struct LinkMade {
    pub(crate) id: Uuid,
    /// Administration by the provider's group, until when.
    pub(crate) admin_until: Option<i64>,
}

/// How a session starts.
#[derive(Clone)]
pub(crate) struct SessionStart {
    pub(crate) link: Option<Uuid>,
    pub(crate) confirmed_until: i64,
    pub(crate) confirmed_by_link: bool,
    pub(crate) sign_out_hint: Option<String>,
    /// It's made with its account, so its device is no news to anyone.
    pub(crate) new_account: bool,
}

impl SessionStart {
    /// Signing in with the password, which counts as confirming (but for
    /// an administrator by a provider's group, whose sessions confirm only
    /// through the provider).
    pub(crate) fn password(now: i64) -> Self {
        Self {
            link: None,
            confirmed_until: now + ms(CONFIRMED_FOR),
            confirmed_by_link: false,
            sign_out_hint: None,
            new_account: false,
        }
    }

    /// The session signing in whoever just made the account.
    pub(crate) fn of_a_new_account(self) -> Self {
        Self { new_account: true, ..self }
    }
}

/// The role a main profile stored as `stored` has: an administrator while
/// a provider's group grants it, for a member's main profile alone. The
/// owner is never changed by a group, and a group never makes an owner.
pub(crate) fn effective_role(stored: Role, main: bool, admin_until: Option<i64>) -> Role {
    match (stored, main, admin_until) {
        (Role::Member, true, Some(_)) => Role::Administrator,
        _ => stored,
    }
}

/// Whether the provider signed the person in within [`FRESH_WITHIN`] of
/// `now` (and not later than a minute from now: clocks differ).
fn fresh(identity: &VerifiedIdentity, now: i64) -> bool {
    identity.auth_time.is_some_and(|at| at <= now + 60_000 && now - at <= ms(FRESH_WITHIN))
}

/// How a session signed in through `made` starts. A sign-in the provider
/// made just now counts as confirming; for an administrator by the group,
/// it lasts 4 hours from when the grant was given, not from its last use.
pub(crate) fn session_start_through(
    made: &LinkMade,
    role: Role,
    identity: &VerifiedIdentity,
    now: i64,
) -> SessionStart {
    let fresh = fresh(identity, now);
    let granted = made.admin_until.filter(|_| role == Role::Administrator);
    let confirmed_until = match (fresh, granted) {
        (false, _) => 0,
        (true, Some(until)) => until,
        (true, None) => now + ms(CONFIRMED_FOR),
    };
    SessionStart {
        link: Some(made.id),
        confirmed_until,
        confirmed_by_link: fresh,
        sign_out_hint: identity.sign_out_hint.clone(),
        new_account: false,
    }
}

/// A sign-in name made from what the provider suggests: unprintable
/// characters out, short enough to be made unique.
fn name_from(suggested: Option<&str>) -> String {
    let cleaned: String = suggested.unwrap_or_default().chars().filter(|c| !c.is_control()).collect();
    let cleaned: String = cleaned.trim().chars().take(NAME_AT_MOST - 3).collect();
    check_name("name", &cleaned).unwrap_or_else(|_| "member".to_owned())
}

impl Accounts {
    /// Finishes the sign-in the provider's answer at the callback belongs
    /// to: `binding` is the browser's (its cookie), `session_token` its
    /// session's, if it has one. Refusals are answers, not errors; an error
    /// is the database's.
    pub async fn sso_finish(
        &self,
        callback: &Callback,
        binding: Binding<'_>,
        session_token: Option<&str>,
        device: &Device,
    ) -> Result<Answered, AccountsError> {
        let refused = |why: Refusal, return_to: &str| Finished::Refused { why, return_to: return_to.to_owned() };
        let unknown = |finished| Ok(Answered { finished, https: None });
        let Some(state) = callback.get("state") else { return unknown(refused(Refusal::Expired, SIGN_IN_PAGE)) };
        let flow = match self.take_flow(state, binding) {
            Ok(flow) => flow,
            Err(None) => return unknown(refused(Refusal::Expired, SIGN_IN_PAGE)),
            Err(Some(flow)) => {
                // Started in another browser: one person's answer is never
                // finished in another's.
                audit(flow.provider, None, "refused an answer that came back to another browser");
                let finished = refused(Refusal::Refused, back(&flow.purpose, &flow.return_to));
                return Ok(Answered { finished, https: Some(flow.https) });
            }
        };
        let https = flow.https;
        let finished = self.finish_flow(flow, callback, binding.for_https(https), session_token, device).await?;
        Ok(Answered { finished, https: Some(https) })
    }

    /// [`Self::sso_finish`], for the flow the answer's `state` named and
    /// the browser's `binding` matched.
    async fn finish_flow(
        &self,
        flow: Flow,
        callback: &Callback,
        binding: Option<&str>,
        session_token: Option<&str>,
        device: &Device,
    ) -> Result<Finished, AccountsError> {
        let refused = |why: Refusal, return_to: &str| Finished::Refused { why, return_to: return_to.to_owned() };
        let return_to = flow.return_to.clone();
        let fail = back(&flow.purpose, &return_to).to_owned();
        let Some(provider) = self.provider_row(flow.provider).await? else {
            return Ok(refused(Refusal::Off, &fail));
        };
        if !provider.enabled && !matches!(flow.purpose, Purpose::Try { .. }) {
            return Ok(refused(Refusal::Off, &fail));
        }
        // A flow that belongs to a session finishes only in that session.
        if let Some(session) = flow.purpose.session() {
            let viewer = match session_token {
                Some(token) => self.session_untouched(token).await?,
                None => None,
            };
            if viewer.is_none_or(|v| v.session != session) {
                audit(provider.id, None, "refused an answer for a session that isn't this browser's");
                return Ok(refused(Refusal::Refused, &fail));
            }
        }
        let Some(kind) = self.kind(&provider.kind) else { return Ok(refused(Refusal::Off, &fail)) };
        let secret = match self.open_secret(&provider) {
            Ok(secret) => secret,
            Err(AccountsError::Provider(err)) => {
                tracing::error!(provider = %provider.id, "a provider's client secret can't be opened: {err}");
                return Ok(refused(Refusal::Refused, &fail));
            }
            Err(err) => return Err(err),
        };
        let redirect = redirect_address(&provider.address);
        let kind_provider = KindProvider {
            id: provider.id,
            settings: &provider.settings,
            secret: secret.as_deref().map(String::as_str),
            redirect: &redirect,
        };
        let identity = match kind.finish(kind_provider, &flow.secrets, callback).await {
            Ok(identity) => {
                self.provider_answered(&provider, Some(ProviderState::Working)).await;
                identity
            }
            Err(err) => {
                self.provider_answered(&provider, ProviderState::of(&err)).await;
                audit(provider.id, None, &format!("refused a sign-in: {err}"));
                return Ok(refused(Refusal::of(&err), &fail));
            }
        };
        match flow.purpose {
            Purpose::SignIn => self.sign_in_through(&provider, identity, device, return_to).await,
            Purpose::Invitation(invitation) => {
                if self.linked_account(provider.id, &identity.subject).await?.is_some() {
                    audit(provider.id, None, "refused an invitation: the identity is linked to another account");
                    return Ok(refused(Refusal::Taken, &return_to));
                }
                match self.waiting_by_id(invitation).await {
                    Ok(_) => {}
                    Err(AccountsError::Conflict(Clash::InvitationGone(_)) | AccountsError::NotFound) => {
                        return Ok(refused(Refusal::InvitationGone, &return_to));
                    }
                    Err(err) => return Err(err),
                }
                // The binding was checked with the flow: it's there.
                if let Some(binding) = binding {
                    self.keep_join(binding, flow.https, provider.id, invitation, identity);
                }
                Ok(Finished::Joining { return_to })
            }
            Purpose::Link { account, .. } => match self.link_identity(provider.id, account, &identity).await? {
                Ok(()) => {
                    audit(provider.id, Some(account), "linked from Account → Sign-in");
                    Ok(Finished::Linked { return_to })
                }
                Err(why) => Ok(refused(why, &return_to)),
            },
            Purpose::Confirm { session, account, email } => {
                let linked = self.linked_account(provider.id, &identity.subject).await?;
                let Some((linked_to, link)) = linked.filter(|(a, _)| *a == account) else {
                    audit(provider.id, Some(account), "refused confirming: another identity signed in");
                    return Ok(refused(Refusal::NotThisAccount, &return_to));
                };
                let now = self.now();
                if !fresh(&identity, now) {
                    audit(
                        provider.id,
                        Some(linked_to),
                        "refused confirming: the provider didn't sign in again just now",
                    );
                    return Ok(refused(Refusal::NotFresh, &return_to));
                }
                let mut tx = self.inner.db.write().await?;
                let made = self.refresh_link(&mut tx, link, provider.admin_group.as_deref(), &identity).await?;
                let role = crate::main_role(&mut *tx, account).await?;
                let start = session_start_through(&made, effective_role(role, true, made.admin_until), &identity, now);
                if email {
                    let until = now + 120_000;
                    sqlx::query!(
                        "UPDATE sessions SET email_until=?2,email_second=?3 WHERE id=?1 AND account_id=?4
                        AND profile_id IN (SELECT id FROM profiles WHERE main=1)",
                        session,
                        until,
                        identity.second_factor,
                        account
                    )
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query!(
                        "UPDATE sessions SET confirmed_until = ?2, confirmed_by_link = 1 WHERE id = ?1 AND account_id = ?3",
                        session,
                        start.confirmed_until,
                        account
                    )
                    .execute(&mut *tx)
                    .await?;
                }
                // The provider's newer ID token is the hint from now on, for
                // a session it signed in.
                if let Some(hint) = start.sign_out_hint.as_deref()
                    && let Some(sealed) = self.seal_sign_out_hint(&mut tx, link, session, hint).await?
                {
                    sqlx::query!(
                        "UPDATE sessions SET sign_out_hint_nonce = ?2, sign_out_hint_sealed = ?3
                         WHERE id = ?1 AND account_id = ?4 AND link_id = ?5",
                        session,
                        sealed.nonce,
                        sealed.sealed,
                        account,
                        link
                    )
                    .execute(&mut *tx)
                    .await?;
                }
                tx.commit().await?;
                audit(provider.id, Some(account), "confirmed through the provider");
                Ok(Finished::Confirmed { return_to })
            }
            Purpose::Try { session } => {
                let linked = self.linked_account(provider.id, &identity.subject).await?;
                let linked_to = match linked {
                    Some((account, _)) => {
                        sqlx::query_scalar!("SELECT name FROM accounts WHERE id = ?1", account)
                            .fetch_optional(self.inner.db.read())
                            .await?
                    }
                    None => None,
                };
                let in_group = |group: &Option<String>| group.as_ref().is_some_and(|g| identity.groups.contains(g));
                let would_make_account = linked.is_none()
                    && match provider.new_accounts {
                        NewAccounts::Nobody => false,
                        NewAccounts::Anyone => true,
                        NewAccounts::Group => in_group(&provider.new_accounts_group),
                    };
                self.keep_try(
                    session,
                    Tried {
                        provider: provider.id,
                        administrator: in_group(&provider.admin_group),
                        subject: identity.subject,
                        name: identity.name,
                        groups: identity.groups,
                        second_factor: identity.second_factor,
                        linked_to,
                        would_make_account,
                    },
                );
                audit(provider.id, None, "the owner tried a sign-in");
                Ok(Finished::Tried { return_to })
            }
        }
    }

    /// Links `account` to `identity` at `provider`: refused when the
    /// identity is linked to another account, or the account has a link
    /// through it already. Linked to this account already, it's done.
    pub(super) async fn link_identity(
        &self,
        provider: Uuid,
        account: Uuid,
        identity: &VerifiedIdentity,
    ) -> Result<Result<(), Refusal>, AccountsError> {
        match self.linked_account(provider, &identity.subject).await? {
            Some((other, _)) if other != account => {
                audit(provider, Some(account), "refused linking: the identity is linked to another account");
                return Ok(Err(Refusal::Taken));
            }
            Some(_) => return Ok(Ok(())),
            None => {}
        }
        let mut tx = self.inner.db.write().await?;
        let has = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM sign_in_links WHERE provider_id = ?1 AND account_id = ?2) AS "has!: bool""#,
            provider,
            account
        )
        .fetch_one(&mut *tx)
        .await?;
        let taken = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM sign_in_links WHERE provider_id = ?1 AND subject = ?2) AS "taken!: bool""#,
            provider,
            identity.subject
        )
        .fetch_one(&mut *tx)
        .await?;
        if has || taken {
            return Ok(Err(if taken { Refusal::Taken } else { Refusal::AlreadyLinked }));
        }
        self.insert_link(&mut tx, provider, account, identity).await?;
        tx.commit().await?;
        Ok(Ok(()))
    }

    /// Signs in the identity `provider` verified: through its link, or by
    /// an automatic account, or refused.
    pub(super) async fn sign_in_through(
        &self,
        provider: &super::providers::ProviderRow,
        identity: VerifiedIdentity,
        device: &Device,
        return_to: String,
    ) -> Result<Finished, AccountsError> {
        let refused = |why: Refusal| Finished::Refused { why, return_to: SIGN_IN_PAGE.to_owned() };
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        let found = sqlx::query!(
            r#"SELECT l.id AS "link!: Uuid", l.account_id AS "account!: Uuid", a.disabled AS "disabled!: bool"
               FROM sign_in_links l JOIN accounts a ON a.id = l.account_id
               WHERE l.provider_id = ?1 AND l.subject = ?2"#,
            provider.id,
            identity.subject
        )
        .fetch_optional(&mut *tx)
        .await?;
        let first = found.is_none();
        let (account, made) = match found {
            Some(found) if found.disabled => {
                audit(provider.id, Some(found.account), "refused a sign-in: the account is disabled");
                return Ok(refused(Refusal::Disabled));
            }
            Some(found) => {
                let made = self.refresh_link(&mut tx, found.link, provider.admin_group.as_deref(), &identity).await?;
                (found.account, made)
            }
            None => {
                let in_group = provider.new_accounts_group.as_ref().is_some_and(|g| identity.groups.contains(g));
                match provider.new_accounts {
                    NewAccounts::Nobody => {
                        audit(provider.id, None, "refused a sign-in: the identity isn't linked");
                        return Ok(refused(Refusal::NotLinked));
                    }
                    NewAccounts::Group if !in_group => {
                        audit(provider.id, None, "refused a sign-in: the identity isn't linked, nor in the group");
                        return Ok(refused(Refusal::NotInGroup));
                    }
                    NewAccounts::Group | NewAccounts::Anyone => {
                        let (account, made) = self.automatic_account(&mut tx, provider, &identity).await?;
                        audit(provider.id, Some(account), "made an account at a first sign-in");
                        (account, made)
                    }
                }
            }
        };
        let profile =
            sqlx::query!(r#"SELECT id AS "id!: Uuid", role FROM profiles WHERE account_id = ?1 AND main = 1"#, account)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AccountsError::NotFound)?;
        let role = effective_role(Role::from_number(profile.role), true, made.admin_until);
        let mut start = session_start_through(&made, role, &identity, now);
        if first {
            start = start.of_a_new_account();
        }
        // A provider's sign-in that took a second step of its own (its
        // `amr`) counts as two-step; one that didn't waits for Bosh's, where
        // the account's is on. (The two-step row is read outside the
        // write, which doesn't touch it.)
        if !identity.second_factor
            && let Some(due) = self
                .second_step_due(
                    account,
                    profile.id,
                    device,
                    start.clone(),
                    crate::two_step::Then { return_to: Some(return_to.clone()), password_hash: None },
                )
                .await?
        {
            tx.commit().await?;
            audit(provider.id, Some(account), "signed in: waits for its second step");
            return Ok(Finished::SecondStep { due: Box::new(due), return_to });
        }
        let token = self.insert_session_as(&mut tx, account, profile.id, device, start).await?;
        tx.commit().await?;
        if first && provider.starting.home {
            self.home_changed();
        }
        audit(provider.id, Some(account), "signed in");
        let me = self.me(account, profile.id).await?.ok_or(AccountsError::NotFound)?;
        Ok(Finished::SignedIn { signed_in: SignedIn { token, me }, return_to })
    }

    /// Makes an account for an identity at its first sign-in: a member
    /// with no password and the starting limits the owner chose, named
    /// from what the provider suggests, made unique. Never an existing
    /// account's, by name or email.
    async fn automatic_account(
        &self,
        tx: &mut Tx,
        provider: &super::providers::ProviderRow,
        identity: &VerifiedIdentity,
    ) -> Result<(Uuid, LinkMade), AccountsError> {
        let base = name_from(identity.name.as_deref());
        let mut name = base.clone();
        for n in 2..1000 {
            let taken = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM accounts WHERE name = ?1) AS "taken!: bool""#,
                name
            )
            .fetch_one(&mut **tx)
            .await?;
            if !taken {
                break;
            }
            name = format!("{base}{n}");
        }
        let (account, profile) =
            self.insert_account(tx, &name, None, &name, Role::Member, provider.starting.home, false).await?;
        let limits = InvitationLimits {
            libraries: provider.starting.libraries.clone(),
            age_limit: provider.starting.age_limit.clone(),
            ..InvitationLimits::default()
        };
        self.limits().apply_invitation(tx, profile, &limits).await?;
        let made = self.insert_link(tx, provider.id, account, identity).await?;
        Ok((account, made))
    }

    /// The account the identity `subject` at `provider` is linked to, and
    /// the link.
    pub(super) async fn linked_account(
        &self,
        provider: Uuid,
        subject: &str,
    ) -> Result<Option<(Uuid, Uuid)>, AccountsError> {
        let row = sqlx::query!(
            r#"SELECT account_id AS "account!: Uuid", id AS "link!: Uuid" FROM sign_in_links
               WHERE provider_id = ?1 AND subject = ?2"#,
            provider,
            subject
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|r| (r.account, r.link)))
    }

    /// Until when the provider's answer for `identity` grants
    /// administration: 4 hours from now when it's in the group, none when
    /// it isn't (or there's no group), which ends any grant at once.
    fn grant(&self, admin_group: Option<&str>, identity: &VerifiedIdentity) -> Option<i64> {
        admin_group.filter(|g| identity.groups.iter().any(|x| x == g)).map(|_| self.now() + ms(GRANT_LASTS))
    }

    /// Links `account` to `identity` at `provider`.
    pub(crate) async fn insert_link(
        &self,
        tx: &mut Tx,
        provider: Uuid,
        account: Uuid,
        identity: &VerifiedIdentity,
    ) -> Result<LinkMade, AccountsError> {
        let taken = sqlx::query_scalar!(
            r#"SELECT EXISTS (SELECT 1 FROM sign_in_links WHERE provider_id = ?1 AND (subject = ?2 OR account_id = ?3)) AS "taken!: bool""#,
            provider,
            identity.subject,
            account
        )
        .fetch_one(&mut **tx)
        .await?;
        if taken {
            return Err(AccountsError::Conflict(Clash::LinkedElsewhere));
        }
        let admin_group = sqlx::query_scalar!("SELECT admin_group FROM sign_in_providers WHERE id = ?1", provider)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AccountsError::Conflict(Clash::ProviderOff))?;
        let admin_until = self.grant(admin_group.as_deref(), identity);
        let (id, now) = (self.inner.context.new_id(), self.now());
        let name = identity.name.clone().unwrap_or_default();
        sqlx::query!(
            "INSERT INTO sign_in_links (id, provider_id, subject, account_id, name, created, last_used, admin_until, second_factor)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8)",
            id,
            provider,
            identity.subject,
            account,
            name,
            now,
            admin_until,
            identity.second_factor
        )
        .execute(&mut **tx)
        .await?;
        Ok(LinkMade { id, admin_until })
    }

    /// Notes the provider's latest answer on a link: its name for them,
    /// when, whether a second factor was used, and the group's grant, given
    /// again or ended.
    async fn refresh_link(
        &self,
        tx: &mut Tx,
        link: Uuid,
        admin_group: Option<&str>,
        identity: &VerifiedIdentity,
    ) -> Result<LinkMade, AccountsError> {
        let admin_until = self.grant(admin_group, identity);
        let (now, name) = (self.now(), identity.name.clone().unwrap_or_default());
        sqlx::query!(
            "UPDATE sign_in_links SET name = ?2, last_used = ?3, admin_until = ?4, second_factor = ?5 WHERE id = ?1",
            link,
            name,
            now,
            admin_until,
            identity.second_factor
        )
        .execute(&mut **tx)
        .await?;
        Ok(LinkMade { id: link, admin_until })
    }

    /// Makes the account an invitation accepted through a provider waits
    /// for, named `name` (and its main profile `profile_name`), linked to
    /// the identity and with no password, and signs in. A name refused
    /// leaves the invitation waiting for another, without signing in again.
    pub async fn sso_join(
        &self,
        binding: Binding<'_>,
        name: &str,
        profile: crate::invitations::JoinProfile<'_>,
        device: &Device,
    ) -> Result<SignedIn, AccountsError> {
        let (binding, https, provider, invitation, identity) =
            self.take_join(binding).ok_or(AccountsError::NotFound)?;
        let result = async {
            let name = check_name("name", name)?;
            check_name("profile_name", profile.name.unwrap_or(&name))?;
            let row = self.provider_row(provider).await?.filter(|p| p.enabled);
            if row.is_none() {
                return Err(AccountsError::Conflict(Clash::ProviderOff));
            }
            let waiting = self.waiting_by_id(invitation).await?;
            let link = NewLink { provider, identity: &identity };
            self.accept_waiting(&waiting, &name, None, profile, device, Some(link)).await
        }
        .await;
        match result {
            Ok(signed_in) => {
                audit(provider, Some(signed_in.me.account), "an invitation was accepted through the provider");
                Ok(signed_in)
            }
            Err(err @ AccountsError::Invalid { .. }) => {
                self.keep_join(&binding, https, provider, invitation, identity);
                Err(err)
            }
            Err(err) => Err(err),
        }
    }

    /// Where to send a browser signing out of the session `token`, to sign
    /// out at the provider that signed it in too, where its owner turned
    /// that on: asked before the session ends. The provider sends it back
    /// to the sign-in page at the server's saved address after.
    pub async fn sso_sign_out_address(&self, token: &str) -> Result<Option<String>, AccountsError> {
        let Some(hash) = crate::session_hash(token) else { return Ok(None) };
        let row = sqlx::query!(
            r#"SELECT p.id AS "provider!: Uuid", s.id AS "session!: Uuid", s.sign_out_hint_nonce, s.sign_out_hint_sealed
               FROM sessions s
               JOIN sign_in_links l ON l.id = s.link_id JOIN sign_in_providers p ON p.id = l.provider_id
               JOIN sign_in_providers_on o ON o.id = p.id
               WHERE s.token_hash = ?1 AND p.sign_out_there = 1"#,
            hash
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        let Some(row) = row else { return Ok(None) };
        // A hint that doesn't open (sealed with another secret.key) is
        // let go: the provider is asked to sign out without one.
        let hint = match (row.sign_out_hint_nonce, row.sign_out_hint_sealed) {
            (Some(nonce), Some(sealed)) => {
                let opened =
                    super::open_text(&self.sso().hint_sealer, row.session.as_bytes(), &seal::Sealed { nonce, sealed });
                if opened.is_none() {
                    tracing::info!(provider = %row.provider, "a session's sign-out hint couldn't be opened: signing out there without it");
                }
                opened
            }
            _ => None,
        };
        let Some(provider) = self.provider_row(row.provider).await? else { return Ok(None) };
        let Some(kind) = self.kind(&provider.kind) else { return Ok(None) };
        let redirect = redirect_address(&provider.address);
        let kind_provider =
            KindProvider { id: provider.id, settings: &provider.settings, secret: None, redirect: &redirect };
        let back_to = format!("{}{SIGN_IN_PAGE}", provider.address);
        Ok(kind.sign_out_address(kind_provider, hint.as_ref().map(|h| h.as_str()), &back_to).await)
    }

    /// The sign-out hint the session `session`, signed in through `link`,
    /// keeps: sealed, bound to the session, and only while the link's
    /// provider signs out there too. None without `secret.key`.
    pub(crate) async fn seal_sign_out_hint(
        &self,
        tx: &mut Tx,
        link: Uuid,
        session: Uuid,
        hint: &str,
    ) -> Result<Option<seal::Sealed>, AccountsError> {
        let there = sqlx::query_scalar!(
            r#"SELECT p.sign_out_there AS "there: bool" FROM sign_in_links l
               JOIN sign_in_providers p ON p.id = l.provider_id WHERE l.id = ?1"#,
            link
        )
        .fetch_optional(&mut **tx)
        .await?;
        if there != Some(true) {
            return Ok(None);
        }
        Ok(self.seal_text(&self.sso().hint_sealer, session.as_bytes(), hint))
    }
}

/// Where a refused flow sends the browser: the sign-in page for signing
/// in, else the page it started from.
fn back<'a>(purpose: &Purpose, return_to: &'a str) -> &'a str {
    match purpose {
        Purpose::SignIn => SIGN_IN_PAGE,
        _ => return_to,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(auth_time: Option<i64>) -> VerifiedIdentity {
        VerifiedIdentity {
            subject: "s".into(),
            name: None,
            groups: vec![],
            second_factor: false,
            auth_time,
            sign_out_hint: None,
        }
    }

    #[test]
    fn names_from_the_provider_are_cleaned_and_bounded() {
        assert_eq!(name_from(Some(" sam ")), "sam");
        assert_eq!(name_from(Some("a\u{0}b")), "ab");
        assert_eq!(name_from(None), "member");
        assert_eq!(name_from(Some("   ")), "member");
        assert_eq!(name_from(Some(&"x".repeat(200))).chars().count(), NAME_AT_MOST - 3);
    }

    #[test]
    fn a_group_never_changes_an_owner_or_an_administrator() {
        assert_eq!(effective_role(Role::Member, true, Some(1)), Role::Administrator);
        assert_eq!(effective_role(Role::Member, false, Some(1)), Role::Member, "only the main profile");
        assert_eq!(effective_role(Role::Member, true, None), Role::Member);
        assert_eq!(effective_role(Role::Owner, true, Some(1)), Role::Owner);
        assert_eq!(effective_role(Role::Administrator, true, None), Role::Administrator);
    }

    #[test]
    fn only_a_sign_in_just_now_confirms() {
        let now = 1_000_000_000;
        let made = LinkMade { id: Uuid::nil(), admin_until: None };
        let start = session_start_through(&made, Role::Member, &identity(Some(now - 60_000)), now);
        assert!(start.confirmed_by_link);
        assert_eq!(start.confirmed_until, now + ms(CONFIRMED_FOR));
        let stale = session_start_through(&made, Role::Member, &identity(Some(now - ms(FRESH_WITHIN) - 1)), now);
        assert_eq!((stale.confirmed_until, stale.confirmed_by_link), (0, false));
        let unsaid = session_start_through(&made, Role::Member, &identity(None), now);
        assert_eq!(unsaid.confirmed_until, 0, "no auth_time can't confirm");
        let granted = LinkMade { id: Uuid::nil(), admin_until: Some(now + 5) };
        let start = session_start_through(&granted, Role::Administrator, &identity(Some(now)), now);
        assert_eq!(start.confirmed_until, now + 5, "from when the grant was given");
    }
}
