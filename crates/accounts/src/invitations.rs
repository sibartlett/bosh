//! Invitations ([accounts.md](../../../specs/accounts.md#invitations)): an
//! administrator makes one, with the new account's role, home and limits;
//! its code is shown once, as a link the administrator passes on however
//! they like; the person opens it, chooses a sign-in name and password,
//! and lands in their main profile. Each makes one account, within 1 to
//! 30 days (7 by default), and can be withdrawn until it's used.

use std::net::IpAddr;
use std::time::Duration;

use uuid::Uuid;

use crate::limits::address_key;
use crate::{
    Accounts, AccountsError, CODE_ALPHABET, Clash, Device, Forbid, Gone, InvitationLimits, NAME_AT_MOST, Refused, Role,
    SessionViewer, SignedIn, check_name, check_password, hash_token, ms, normalize_code,
};

/// Wrong invitation codes allowed from each address in 15 minutes.
pub const WRONG_CODES: usize = 5;
/// How long an invitation lasts unless it's given another time.
pub const DAYS_BY_DEFAULT: u32 = 7;
/// The longest an invitation lasts.
pub const DAYS_AT_MOST: u32 = 30;
/// An invitation's code: 16 characters of 32, 80 bits.
const CODE_LEN: usize = 16;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// An invitation's code, as the link carries it (`XXXX-XXXX-XXXX-XXXX`).
/// Given once, never stored, never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct InvitationCode(String);

impl InvitationCode {
    fn grouped(plain: &str) -> Self {
        Self(format!("{}-{}-{}-{}", &plain[..4], &plain[4..8], &plain[8..12], &plain[12..]))
    }

    /// A retry can only put a code in the link exactly as Bosh issued it.
    pub fn canonical(code: &str) -> bool {
        let plain = code.replace('-', "");
        plain.len() == CODE_LEN
            && plain.bytes().all(|b| CODE_ALPHABET.contains(&b))
            && Self::grouped(&plain).expose() == code
    }

    /// The code for the link.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for InvitationCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InvitationCode(…)")
    }
}

/// What an administrator asks of a new invitation.
#[derive(Debug, Clone)]
pub struct NewInvitation {
    /// Who it's for, for administrators only; may be empty.
    pub note: String,
    /// Member, or Administrator when the owner makes it.
    pub role: Role,
    /// The new account lives here.
    pub home: bool,
    /// A member's limits; an administrator's are none.
    pub limits: InvitationLimits,
    /// How many days it lasts, 1 to 30.
    pub days: u32,
}

/// Where an invitation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvitationState {
    Waiting,
    Used,
    Expired,
    Withdrawn,
}

/// An invitation, as administrators list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    pub number: i64,
    pub recipient: Option<String>,
    pub delivery: Option<String>,
    pub id: Uuid,
    pub note: String,
    pub role: Role,
    pub home: bool,
    /// Its limits; the defaults, never applied, when they can't be read.
    pub limits: InvitationLimits,
    /// Its limits can't be read (kept by another version): it's listed so
    /// it can be withdrawn, and accepting it is refused.
    pub limits_unreadable: bool,
    /// The profile that made it, if it's still here.
    pub made_by: Option<String>,
    pub created: i64,
    pub expires: i64,
    pub state: InvitationState,
    pub used: Option<i64>,
    /// The sign-in name of the account it made.
    pub used_by: Option<String>,
    /// The account it made, while it's still here.
    pub account: Option<Uuid>,
    pub withdrawn: Option<i64>,
}

/// An invitation as the person opening it sees it: who made it and until
/// when. Never its note or limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvitationPreview {
    pub made_by: Option<String>,
    pub expires: i64,
}

fn can_manage(viewer: &SessionViewer, role: Role) -> bool {
    viewer.role == Role::Owner || (viewer.role == Role::Administrator && role == Role::Member)
}

impl Accounts {
    /// Makes an invitation, for administrators; only the owner invites an
    /// administrator. Its code is in the answer, and nowhere else ever.
    pub async fn make_invitation(
        &self,
        viewer: &SessionViewer,
        new: NewInvitation,
    ) -> Result<(Invitation, InvitationCode), AccountsError> {
        self.make_invitation_to(viewer, new, None).await
    }

    pub async fn make_invitation_to(
        &self,
        viewer: &SessionViewer,
        new: NewInvitation,
        recipient: Option<&str>,
    ) -> Result<(Invitation, InvitationCode), AccountsError> {
        self.administration(viewer).await?;
        match new.role {
            Role::Member => {}
            Role::Administrator if viewer.role == Role::Owner => {}
            Role::Administrator => return Err(AccountsError::Forbidden(Forbid::OwnerOnly)),
            Role::Owner => return Err(AccountsError::Invalid { field: "role", why: Refused::Role }),
        }
        let note = new.note.trim().to_owned();
        if note.chars().count() > NAME_AT_MOST || note.chars().any(char::is_control) {
            return Err(AccountsError::Invalid { field: "note", why: Refused::Note });
        }
        if !(1..=DAYS_AT_MOST).contains(&new.days) {
            return Err(AccountsError::Invalid { field: "days", why: Refused::Expiry });
        }
        let limits = if new.role == Role::Member {
            // In the server's time zone, as limits read the month.
            let now = ::limits::Month::now(&self.inner.context);
            new.limits.checked(now).map_err(|(field, why)| AccountsError::Invalid { field, why })?
        } else {
            InvitationLimits::default()
        };
        let json = serde_json::to_string(&limits)
            .map_err(|_| AccountsError::Invalid { field: "limits", why: Refused::Limits })?;
        let bytes: [u8; CODE_LEN] = self.random();
        let plain: String = bytes.iter().map(|b| char::from(CODE_ALPHABET[usize::from(b % 32)])).collect();
        let code = InvitationCode::grouped(&plain);
        let (id, hash, now) = (self.inner.context.new_id(), hash_token(&plain), self.now());
        let expires = now + ms(DAY * new.days);
        let role = new.role.number();
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "INSERT INTO invitations (id, code_hash, made_by, note, role, home, limits, created, expires, recipient, delivery, number)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, CASE WHEN ?10 IS NOT NULL THEN 'failed' END,
             (SELECT COALESCE(MAX(number),0)+1 FROM invitations))",
            id,
            hash,
            viewer.profile,
            note,
            role,
            new.home,
            json,
            now,
            expires,
            recipient
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        tracing::info!(invitation = %id, by = %viewer.profile, "an invitation was made");
        let made = self.invitation_by_id(viewer, id).await?;
        Ok((made, code))
    }

    /// Every invitation, newest first, for administrators.
    pub async fn invitations(&self, viewer: &SessionViewer) -> Result<Vec<Invitation>, AccountsError> {
        self.administration(viewer).await?;
        self.invitations_where(viewer, None).await
    }

    async fn invitation_by_id(&self, viewer: &SessionViewer, id: Uuid) -> Result<Invitation, AccountsError> {
        self.invitations_where(viewer, Some(id)).await?.into_iter().next().ok_or(AccountsError::NotFound)
    }

    async fn invitations_where(
        &self,
        viewer: &SessionViewer,
        id: Option<Uuid>,
    ) -> Result<Vec<Invitation>, AccountsError> {
        let now = self.now();
        let rows = sqlx::query!(
            r#"SELECT i.id AS "id: Uuid", i.number AS "number!", i.recipient, i.delivery, i.note, i.role, i.home AS "home: bool", i.limits, p.name AS "made_by?",
                      i.created, i.expires, i.used, i.used_by, i.account_id AS "account: Uuid", i.withdrawn
               FROM invitations i LEFT JOIN profiles p ON p.id = i.made_by
               WHERE ?1 IS NULL OR i.id = ?1 ORDER BY i.created DESC, i.id DESC"#,
            id
        )
        .fetch_all(self.inner.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let state = match (row.used, row.withdrawn) {
                    (Some(_), _) => InvitationState::Used,
                    (None, Some(_)) => InvitationState::Withdrawn,
                    (None, None) if row.expires <= now => InvitationState::Expired,
                    (None, None) => InvitationState::Waiting,
                };
                // Listed all the same, so it can be withdrawn, and said to
                // be unreadable rather than shown with limits that look
                // real.
                let role = Role::from_number(row.role);
                let limits =
                    if role == Role::Member { read_limits(&row.limits) } else { Ok(InvitationLimits::default()) };
                let limits = limits.inspect_err(|err| {
                    tracing::warn!(invitation = %row.id, "an invitation's limits can't be read: {err}");
                });
                Invitation {
                    id: row.id,
                    number: row.number,
                    delivery: row.delivery,
                    recipient: row.recipient.filter(|_| state == InvitationState::Waiting && can_manage(viewer, role)),
                    note: row.note,
                    role,
                    home: row.home,
                    limits_unreadable: limits.is_err(),
                    limits: limits.unwrap_or_default(),
                    made_by: row.made_by,
                    created: row.created,
                    expires: row.expires,
                    state,
                    used: row.used,
                    used_by: row.used_by,
                    account: row.account,
                    withdrawn: row.withdrawn,
                }
            })
            .collect())
    }

    /// Withdraws a waiting invitation, for administrators (the owner's
    /// alone for an administrator's invitation, which only the owner
    /// makes): its link stops working at once. It stays listed, as
    /// withdrawn.
    pub async fn withdraw_invitation(&self, viewer: &SessionViewer, id: Uuid) -> Result<Invitation, AccountsError> {
        self.administration(viewer).await?;
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        let row = sqlx::query!("SELECT used, withdrawn, role FROM invitations WHERE id = ?1", id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AccountsError::NotFound)?;
        if !can_manage(viewer, Role::from_number(row.role)) {
            return Err(AccountsError::Forbidden(Forbid::OwnerOnly));
        }
        if row.used.is_some() {
            return Err(AccountsError::Conflict(Clash::InvitationGone(Gone::Used)));
        }
        if row.withdrawn.is_none() {
            sqlx::query!(
                "UPDATE invitations SET recipient=NULL, prefill_hash=NULL, withdrawn = ?2 WHERE id = ?1",
                id,
                now
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        self.invitation_by_id(viewer, id).await
    }

    /// Claim one attempt before contacting SMTP. A crash or lost reply leaves
    /// it uncertain, so a second request cannot send another copy.
    pub async fn begin_delivery(
        &self,
        viewer: &SessionViewer,
        id: Uuid,
        code: &str,
    ) -> Result<(Invitation, String), AccountsError> {
        self.administration(viewer).await?;
        // It goes into the message's link as it was sent here.
        if !InvitationCode::canonical(code) {
            return Err(AccountsError::NotFound);
        }
        let invitation = self.invitation_by_id(viewer, id).await?;
        if invitation.recipient.is_none() || invitation.limits_unreadable {
            return Err(AccountsError::NotFound);
        }
        let token = self.hex::<{ crate::TOKEN_LEN }>();
        let digest = hash_token(&token);
        let hash = hash_token(&normalize_code(code));
        let mut tx = self.inner.db.write().await?;
        let now = self.now();
        let changed = sqlx::query!(
            "UPDATE invitations SET delivery='unknown', prefill_hash=?1
            WHERE id=?2 AND code_hash=?3 AND recipient IS NOT NULL AND delivery IN ('failed','limited')
            AND used IS NULL AND withdrawn IS NULL AND expires>?4",
            digest,
            id,
            hash,
            now
        )
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(AccountsError::NotFound);
        }
        tx.commit().await?;
        Ok((invitation, token))
    }

    pub async fn finish_delivery(&self, id: Uuid, status: &str) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!("UPDATE invitations SET delivery=?2 WHERE id=?1 AND delivery='unknown'", id, status)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn invitation_recipient(
        &self,
        code: &str,
        token: &str,
        device: &Device,
    ) -> Result<Option<String>, AccountsError> {
        let waiting = self.waiting_invitation(code, device).await?;
        let digest = hash_token(token);
        let now = self.now();
        Ok(sqlx::query_scalar!(
            "SELECT recipient FROM invitations WHERE id=?1 AND prefill_hash=?2 AND expires>?3",
            waiting.id,
            digest,
            now
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .flatten())
    }

    pub async fn forget_expired_recipients(&self) -> Result<(), AccountsError> {
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "UPDATE invitations SET recipient=NULL,prefill_hash=NULL WHERE recipient IS NOT NULL AND expires<=?1",
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The waiting invitation with `code`, by the attempt limits: wrong
    /// codes from an address count (a public IPv6 one by its /64,
    /// [`address_key`]), so codes can't be guessed.
    pub(crate) async fn waiting_invitation(&self, code: &str, device: &Device) -> Result<Waiting, AccountsError> {
        let address: Option<IpAddr> = address_key(device.address);
        let at = self.elapsed();
        // Counted before it's looked up, so many at once can't all pass
        // before the first is counted; taken back if it's an invitation's,
        // can't be looked up, or the request was dropped meanwhile.
        let counted = self.count_attempt(
            |attempts| attempts.invitations.wait(&address, at),
            |attempts| attempts.invitations.count(address, at),
            move |attempts| attempts.invitations.uncount(&address, at),
        )?;
        let plain = normalize_code(code);
        let hash = hash_token(&plain);
        let id = sqlx::query_scalar!(r#"SELECT id AS "id: Uuid" FROM invitations WHERE code_hash = ?1"#, hash)
            .fetch_optional(self.inner.db.read())
            .await?;
        let Some(id) = id.filter(|_| plain.len() == CODE_LEN) else {
            counted.keep();
            return Err(AccountsError::NotFound);
        };
        drop(counted);
        self.waiting_by_id(id).await
    }

    /// The invitation `id`, if it's still waiting: for one whose code was
    /// checked already (accepted through a provider, after its sign-in).
    pub(crate) async fn waiting_by_id(&self, id: Uuid) -> Result<Waiting, AccountsError> {
        let row = sqlx::query!(
            r#"SELECT i.id AS "id: Uuid", i.role, i.home AS "home: bool", i.limits, p.name AS "made_by?",
                      i.expires, i.used, i.withdrawn
               FROM invitations i LEFT JOIN profiles p ON p.id = i.made_by WHERE i.id = ?1"#,
            id
        )
        .fetch_optional(self.inner.db.read())
        .await?
        .ok_or(AccountsError::NotFound)?;
        if let Some(gone) = gone(row.used, row.withdrawn, row.expires, self.now()) {
            return Err(AccountsError::Conflict(Clash::InvitationGone(gone)));
        }
        Ok(Waiting {
            id: row.id,
            role: Role::from_number(row.role),
            home: row.home,
            // An administrator's carries none to apply.
            limits: match Role::from_number(row.role) {
                Role::Member => read_limits(&row.limits).map_err(|err| {
                    tracing::warn!(invitation = %row.id, "an invitation's limits can't be read: {err}");
                    AccountsError::Conflict(Clash::InvitationUnreadable)
                })?,
                _ => InvitationLimits::default(),
            },
            made_by: row.made_by,
            expires: row.expires,
        })
    }

    /// What the invitation with `code` shows the person opening it.
    pub async fn invitation_preview(&self, code: &str, device: &Device) -> Result<InvitationPreview, AccountsError> {
        let waiting = self.waiting_invitation(code, device).await?;
        Ok(InvitationPreview { made_by: waiting.made_by, expires: waiting.expires })
    }

    /// Accepts the invitation with `code`: makes its account, with `name`
    /// and `password`, its role, home and limits, and signs in to its main
    /// profile on `device`. With `linked`, a direct kind's provider and the
    /// identity it verified (a device's Tailscale user), the account is
    /// linked to it in the same step; a password is chosen all the same.
    pub async fn accept_invitation(
        &self,
        code: &str,
        name: &str,
        password: &str,
        profile: JoinProfile<'_>,
        device: &Device,
        linked: Option<(Uuid, crate::sso::VerifiedIdentity)>,
    ) -> Result<SignedIn, AccountsError> {
        // While password sign-in is off, invitations join through the
        // provider only (accounts.md#password-sign-in).
        if !self.password_sign_in().await? {
            return Err(AccountsError::Forbidden(Forbid::PasswordSignInOff));
        }
        let waiting = self.waiting_invitation(code, device).await?;
        let linked = match linked {
            Some((provider, identity)) => Some((provider, self.direct_joining(provider, identity).await?)),
            None => None,
        };
        let name = check_name("name", name)?;
        check_name("profile_name", profile.name.unwrap_or(&name))?;
        check_password(password, &name)?;
        let hash = self.inner.passwords.hash(password, self.random()).await?;
        let link = linked.as_ref().map(|(provider, identity)| NewLink { provider: *provider, identity });
        let signed_in = self.accept_waiting(&waiting, &name, Some(&hash), profile, device, link).await?;
        if let Some((provider, _)) = linked {
            crate::sso::joined(provider, signed_in.me.account);
        }
        Ok(signed_in)
    }

    /// Accepts `waiting`: makes its account, named `name` (checked), with
    /// `hash` as its password, or none for an account that signs in through
    /// `link`, the provider's identity it's linked to in the same step.
    pub(crate) async fn accept_waiting(
        &self,
        waiting: &Waiting,
        name: &str,
        hash: Option<&str>,
        profile: JoinProfile<'_>,
        device: &Device,
        link: Option<NewLink<'_>>,
    ) -> Result<SignedIn, AccountsError> {
        let profile_name = check_name("profile_name", profile.name.unwrap_or(name))?;
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        // Taken here, in the transaction, so a code used twice at once makes
        // one account.
        let taken = sqlx::query!(
            "UPDATE invitations SET recipient=NULL, prefill_hash=NULL, used = ?2, used_by = ?3
             WHERE id = ?1 AND used IS NULL AND withdrawn IS NULL AND expires > ?2",
            waiting.id,
            now,
            name
        )
        .execute(&mut *tx)
        .await?;
        if taken.rows_affected() != 1 {
            // Gone since it was looked up: used at the same time, most
            // likely, but it says how.
            let row = sqlx::query!("SELECT used, withdrawn, expires FROM invitations WHERE id = ?1", waiting.id)
                .fetch_one(&mut *tx)
                .await?;
            let gone = gone(row.used, row.withdrawn, row.expires, now).unwrap_or(Gone::Used);
            return Err(AccountsError::Conflict(Clash::InvitationGone(gone)));
        }
        let email = profile.email;
        let (account, profile) =
            self.insert_account(&mut tx, name, hash, &profile_name, waiting.role, waiting.home, false).await?;
        crate::email::initial(&mut tx, account, email).await?;
        sqlx::query!("UPDATE invitations SET account_id = ?2 WHERE id = ?1", waiting.id, account)
            .execute(&mut *tx)
            .await?;
        if waiting.role == Role::Member {
            self.limits().apply_invitation(&mut tx, profile, &waiting.limits).await?;
        }
        let password = crate::sso::SessionStart::password(now);
        let start = match link {
            // A password chosen as well (a direct kind's link): the session
            // is confirmed as any new account's is, and records the link, so
            // unlinking it (a lost phone's) can sign it out.
            Some(link) if hash.is_some() => {
                let made = self.insert_link(&mut tx, link.provider, account, link.identity).await?;
                crate::sso::SessionStart { link: Some(made.id), ..password }
            }
            Some(link) => {
                let made = self.insert_link(&mut tx, link.provider, account, link.identity).await?;
                let role = crate::sso::effective_role(waiting.role, true, made.admin_until);
                crate::sso::session_start_through(&made, role, link.identity, now)
            }
            None => password,
        };
        let token = self.insert_session_as(&mut tx, account, profile, device, start.of_a_new_account()).await?;
        tx.commit().await?;
        if waiting.home {
            self.home_changed();
        }
        tracing::info!(account = %account, invitation = %waiting.id, "an invitation made an account");
        // Read back: an account with a password sets two-step sign-in up
        // first where it's required.
        let me = self.me(account, profile).await?.ok_or(AccountsError::NotFound)?;
        Ok(SignedIn { token, me })
    }
}

/// A provider's identity an account is linked to as it's made.
#[derive(Clone, Copy)]
pub(crate) struct NewLink<'a> {
    pub(crate) provider: Uuid,
    pub(crate) identity: &'a crate::sso::VerifiedIdentity,
}

/// How an invitation went, if it's no longer waiting at `now`. Used before
/// it was withdrawn, if both; withdrawn before it expired.
fn gone(used: Option<i64>, withdrawn: Option<i64>, expires: i64, now: i64) -> Option<Gone> {
    match (used, withdrawn) {
        (Some(_), _) => Some(Gone::Used),
        (None, Some(_)) => Some(Gone::Withdrawn),
        (None, None) if expires <= now => Some(Gone::Expired),
        (None, None) => None,
    }
}

pub(crate) struct Waiting {
    pub(crate) id: Uuid,
    role: Role,
    home: bool,
    limits: InvitationLimits,
    made_by: Option<String>,
    expires: i64,
}

/// An invitation's limits as kept. Unreadable ones (from another version)
/// refuse it ([`Clash::InvitationUnreadable`]) rather than make an account
/// without them.
fn read_limits(json: &str) -> Result<InvitationLimits, AccountsError> {
    serde_json::from_str(json).map_err(|err| AccountsError::from(sqlx::Error::Decode(Box::new(err))))
}

/// Only the details submitted by the person joining, independent of delivery.
#[derive(Default)]
pub struct JoinProfile<'a> {
    pub name: Option<&'a str>,
    pub email: Option<&'a str>,
}
