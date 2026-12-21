//! Quick Connect ([jellyfin.md](../../../specs/jellyfin.md#quick-connect),
//! [accounts.md](../../../specs/accounts.md#quick-connect-approval)):
//! a Jellyfin app asks for a code, a person signed in to the web client
//! approves it as one of the account's profiles, and the app signs in with
//! the secret it kept, getting a Jellyfin token for that profile.
//!
//! A code lasts 10 minutes and is used once; its secret signs in only the
//! device that asked. Codes are 6 digits, so approving is limited: 10
//! wrong codes in a minute lock a person out of it for 10 minutes.
//! Starting codes is limited per address, and in all.

use std::net::IpAddr;
use std::time::Duration;

use context::ms;
use uuid::Uuid;

use crate::jellyfin::{JellyfinSignedIn, MadeBy, clean, clean_device_id};
use crate::{Accounts, AccountsError, AppDevice, Clash, Forbid, Me, Refused, SessionViewer, TOKEN_LEN, hash_token};

/// How long a code lasts from when the app asked.
pub const QUICK_CONNECT_LASTS: Duration = Duration::from_secs(10 * 60);
/// An approved code waits at least this long for its app to sign in, so an
/// approval near the end isn't lost before the app's next look (they look
/// every 5 seconds).
const APPROVED_WAITS: Duration = Duration::from_secs(60);
/// Wrong codes a person may type in [`WRONG_CODES_WINDOW`]...
pub const WRONG_CODES: usize = 10;
pub const WRONG_CODES_WINDOW: Duration = Duration::from_secs(60);
/// ...before approving is locked for them this long.
pub const LOCKED_FOR: Duration = Duration::from_secs(10 * 60);
/// Codes an address may start in [`STARTS_WINDOW`].
pub const STARTS_FROM_AN_ADDRESS: usize = 20;
pub const STARTS_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Codes waiting at once from one network ([`network_of`]): a flood from
/// one can't use up everyone's.
const WAITING_FROM_A_NETWORK: i64 = 100;
/// Codes waiting at once from networks away from home, in all: a bound, so
/// a flood from many networks can't fill the database or crowd the codes.
/// Codes asked from a local network don't count toward it, so the
/// household's own apps get theirs whatever comes from outside; behind a
/// proxy the owner hasn't named, everything looks local (one network,
/// bounded by [`WAITING_FROM_A_NETWORK`] alone).
const WAITING_AWAY_AT_MOST: i64 = 10_000;
/// How long after its app signs in an approval can still be undone; past
/// it, the app is ended in Apps and devices, by its rules.
pub const UNDO_WITHIN: Duration = Duration::from_secs(10 * 60);
/// Digits in a code.
const CODE_DIGITS: usize = 6;

/// A code an app asked for: the code to show, and the secret it keeps.
#[derive(Debug)]
pub struct QuickConnectStarted {
    pub code: String,
    pub secret: QuickConnectSecret,
    /// When it was asked, in milliseconds since 1970.
    pub created: i64,
}

/// A request's secret: 256 random bits, as hex. Given to the app once,
/// never stored, never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct QuickConnectSecret(String);

impl QuickConnectSecret {
    /// The secret, for the one place it goes: the app's answer.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for QuickConnectSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QuickConnectSecret(…)")
    }
}

/// A request as its app polls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickConnectState {
    pub code: String,
    pub app: AppDevice,
    pub created: i64,
    /// Approved: the app may sign in.
    pub approved: bool,
}

/// A request as the person approving it sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickConnectWaiting {
    /// The request, which approving names with its code: a code ended and
    /// given again to another app isn't approved by mistake.
    pub id: Uuid,
    /// As the app names itself ("Swiftfin").
    pub app: String,
    pub version: String,
    /// As the app names its device ("Living room Apple TV").
    pub device: String,
    /// Where it was asked from; empty when unknown.
    pub address: String,
    pub path_home: Option<bool>,
    pub created: i64,
    pub expires: i64,
    /// When it was looked up, as the server counts.
    pub now: i64,
}

/// A code as people may type it: spaces and dashes left out.
fn normalize_code(code: &str) -> String {
    code.chars().filter(|c| !matches!(c, ' ' | '-' | '\u{a0}')).collect()
}

/// Whether `code` could be a code at all.
fn is_code(code: &str) -> bool {
    code.len() == CODE_DIGITS && code.bytes().all(|b| b.is_ascii_digit())
}

/// A secret as apps send it back: Jellyfin writes them in capitals.
fn secret_hash(secret: &str) -> Option<Vec<u8>> {
    let secret = secret.trim();
    (secret.len() == TOKEN_LEN * 2 && secret.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| hash_token(&secret.to_ascii_lowercase()))
}

/// Who starting codes counts against: the address, but an IPv6 address's
/// /64, which one home or one host is given whole.
fn starts_key(address: Option<IpAddr>) -> Option<IpAddr> {
    match address? {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => Some(IpAddr::V4(v4)),
            None => Some(IpAddr::V6((u128::from(v6) & !((1u128 << 64) - 1)).into())),
        },
        v4 => Some(v4),
    }
}

/// The network a code is asked from, as waiting codes are bounded by: an
/// IPv4 address's /24, an IPv6 address's /48 (a site's, which one home or
/// one host may be given whole); empty when unknown.
fn network_of(address: Option<IpAddr>) -> String {
    match address.map(|a| a.to_canonical()) {
        Some(IpAddr::V4(v4)) => {
            let [a, b, c, _] = v4.octets();
            format!("{a}.{b}.{c}.0/24")
        }
        Some(IpAddr::V6(v6)) => {
            let site = std::net::Ipv6Addr::from(u128::from(v6) & !((1u128 << 80) - 1));
            format!("{site}/48")
        }
        None => String::new(),
    }
}

/// Whether `address` is on a local network (private, link-local,
/// unique-local) or this computer, by the rule places shares
/// (`addresses::local`), but Tailscale's IPv6 range, away as its IPv4 one
/// (100.64.0.0/10) is. It doesn't take the server's own networks, as
/// playback's home does, on purpose: the server's own IPv6 prefix may be a
/// hosting provider's, shared with strangers, who mustn't get the
/// household's exemption from the bound on codes. Through a proxy the
/// owner hasn't named, forwarded requests count as away; through a named one, the
/// client's own address counts (remote.md#named-proxies).
fn local(address: IpAddr) -> bool {
    addresses::local(address) && !addresses::tailscale(address)
}

impl Accounts {
    /// Whether Quick Connect is on (Settings → Other apps). On by default.
    pub async fn quick_connect_on(&self) -> Result<bool, AccountsError> {
        Ok(sqlx::query_scalar!(r#"SELECT quick_connect AS "on: bool" FROM jellyfin_settings WHERE id = 1"#)
            .fetch_optional(self.inner.db.read())
            .await?
            .unwrap_or(true))
    }

    /// Turns Quick Connect on or off. Turned off, codes waiting go: none
    /// can be approved, and none signs in.
    pub async fn set_quick_connect(&self, on: bool) -> Result<(), AccountsError> {
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "INSERT INTO jellyfin_settings (id, quick_connect) VALUES (1, ?1)
                      ON CONFLICT (id) DO UPDATE SET quick_connect = ?1",
            on
        )
        .execute(&mut *tx)
        .await?;
        if !on {
            sqlx::query!("DELETE FROM quick_connect_requests").execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// A new code for `app`, asked from `address`. Refused while Quick
    /// Connect is off, for an app that doesn't name its device (whose
    /// secret couldn't be tied to it), and past the limits.
    pub async fn start_quick_connect(
        &self,
        app: &AppDevice,
        address: Option<IpAddr>,
    ) -> Result<QuickConnectStarted, AccountsError> {
        self.start_quick_connect_from(app, address, None).await
    }

    /// Starts a code, keeping how the app reached us for the approval and token.
    pub async fn start_quick_connect_from(
        &self,
        app: &AppDevice,
        address: Option<IpAddr>,
        path_home: Option<bool>,
    ) -> Result<QuickConnectStarted, AccountsError> {
        if !self.quick_connect_on().await? {
            return Err(AccountsError::Forbidden(Forbid::QuickConnectOff));
        }
        let device_id = clean_device_id(&app.device_id);
        if device_id.is_empty() {
            return Err(AccountsError::Invalid { field: "device_id", why: Refused::Name });
        }
        let (at, key) = (self.elapsed(), starts_key(address));
        let counted = self.count_attempt(
            |attempts| attempts.quick_connect_starts.wait(&key, at),
            |attempts| attempts.quick_connect_starts.count(key, at),
            move |attempts| attempts.quick_connect_starts.uncount(&key, at),
        )?;
        let secret_bytes: [u8; TOKEN_LEN] = self.random();
        let secret: String = secret_bytes.iter().map(|b| format!("{b:02X}")).collect();
        let hash = hash_token(&secret.to_ascii_lowercase());
        let (id, now) = (self.inner.context.new_id(), self.now());
        let expires = now + ms(QUICK_CONNECT_LASTS);
        let (app_name, device, version) = (clean(&app.app), clean(&app.device), clean(&app.version));
        let address_text = address.map(|a| a.to_string()).unwrap_or_default();
        let network = network_of(address);
        let away = path_home == Some(false) || !address.is_some_and(local);
        let mut tx = self.inner.db.write().await?;
        // Again in the write, as turning it off deletes the requests: one
        // checked before it, and inserted after, would outlive it.
        let on = sqlx::query_scalar!(r#"SELECT quick_connect AS "on: bool" FROM jellyfin_settings WHERE id = 1"#)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or(true);
        if !on {
            return Err(AccountsError::Forbidden(Forbid::QuickConnectOff));
        }
        sqlx::query!("DELETE FROM quick_connect_requests WHERE expires <= ?1", now).execute(&mut *tx).await?;
        let from_network =
            sqlx::query_scalar!("SELECT COUNT(*) FROM quick_connect_requests WHERE network = ?1", network)
                .fetch_one(&mut *tx)
                .await?;
        if from_network >= WAITING_FROM_A_NETWORK {
            tracing::warn!(
                "Quick Connect has {from_network} codes waiting from one network, so it's given no more until some end"
            );
            return Err(AccountsError::TooManyAttempts { retry_after: Duration::from_secs(60) });
        }
        if away {
            let waiting = sqlx::query_scalar!("SELECT COUNT(*) FROM quick_connect_requests WHERE away = 1")
                .fetch_one(&mut *tx)
                .await?;
            if waiting >= WAITING_AWAY_AT_MOST {
                tracing::warn!(
                    "Quick Connect has {waiting} codes waiting, so no more are given out away from home until some end"
                );
                return Err(AccountsError::TooManyAttempts { retry_after: Duration::from_secs(60) });
            }
        }
        // A code no request waiting has: with at most a hundredth of a
        // million waiting from away, the first try nearly always is.
        let mut code = String::new();
        for _ in 0..20 {
            let candidate = self.random_code();
            let taken = sqlx::query_scalar!("SELECT COUNT(*) FROM quick_connect_requests WHERE code = ?1", candidate)
                .fetch_one(&mut *tx)
                .await?;
            if taken == 0 {
                code = candidate;
                break;
            }
        }
        if code.is_empty() {
            return Err(AccountsError::TooManyAttempts { retry_after: Duration::from_secs(60) });
        }
        sqlx::query!(
            "INSERT INTO quick_connect_requests (id, code, secret_hash, app, device, device_id, version, address,
                 created, expires, network, away, path_home)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            id,
            code,
            hash,
            app_name,
            device,
            device_id,
            version,
            address_text,
            now,
            expires,
            network,
            away,
            path_home
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        counted.keep();
        tracing::info!(request = %id, "a Jellyfin app asked for a Quick Connect code");
        Ok(QuickConnectStarted { code, secret: QuickConnectSecret(secret), created: now })
    }

    /// Six random digits, every one as likely.
    fn random_code(&self) -> String {
        loop {
            let n = u32::from_le_bytes(self.random::<4>());
            // The largest multiple of a million a u32 holds: past it, a
            // remainder would favour the lower codes.
            if n < 4_294_000_000 {
                return format!("{:06}", n % 1_000_000);
            }
        }
    }

    /// The request with secret `secret`, as its app polls it: none when
    /// there's no such request waiting (never asked, expired, or used).
    pub async fn quick_connect_state(&self, secret: &str) -> Result<Option<QuickConnectState>, AccountsError> {
        let Some(hash) = secret_hash(secret) else { return Ok(None) };
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT code, app, device, device_id, version, created, approved IS NOT NULL AS "approved!: bool"
               FROM quick_connect_requests WHERE secret_hash = ?1 AND expires > ?2"#,
            hash,
            now
        )
        .fetch_optional(self.inner.db.read())
        .await?;
        Ok(row.map(|row| QuickConnectState {
            code: row.code,
            app: AppDevice { app: row.app, device: row.device, device_id: row.device_id, version: row.version },
            created: row.created,
            approved: row.approved,
        }))
    }

    /// Counts a code typed by `viewer`'s account before it's checked, so
    /// many at once can't all pass the limit.
    fn count_code(&self, viewer: &SessionViewer) -> Result<(crate::Counted<'_>, Duration), AccountsError> {
        let (person, at) = (viewer.account, self.elapsed());
        let counted = self
            .count_attempt(
                |attempts| attempts.quick_connect_codes.wait(&person, at),
                |attempts| attempts.quick_connect_codes.count(person, at),
                move |attempts| attempts.quick_connect_codes.uncount(&person, at),
            )
            .map_err(|err| match err {
                AccountsError::TooManyAttempts { retry_after } => AccountsError::QuickConnectLocked { retry_after },
                err => err,
            })?;
        Ok((counted, at))
    }

    /// A wrong code typed by `viewer`'s account at `at`: it stays counted,
    /// and the tenth in a minute locks approving for 10 minutes.
    fn wrong_code(&self, viewer: &SessionViewer, counted: crate::Counted<'_>, at: Duration) -> AccountsError {
        counted.keep();
        self.attempts().quick_connect_codes.wrong(&viewer.account, at);
        tracing::info!(account = %viewer.account, "a wrong Quick Connect code was typed");
        AccountsError::CodeNotWaiting
    }

    /// The request waiting with `code`, for `viewer` to see before
    /// approving it. A code that isn't waiting (never given, expired,
    /// approved already) is wrong, and counts toward the limit.
    pub async fn look_up_quick_connect(
        &self,
        viewer: &SessionViewer,
        code: &str,
    ) -> Result<QuickConnectWaiting, AccountsError> {
        if !self.quick_connect_on().await? {
            return Err(AccountsError::Forbidden(Forbid::QuickConnectOff));
        }
        let (counted, at) = self.count_code(viewer)?;
        let code = normalize_code(code);
        let now = self.now();
        let row = if is_code(&code) {
            sqlx::query!(
                r#"SELECT id AS "id: Uuid", app, version, device, path_home AS "path_home: bool", address, created, expires
                   FROM quick_connect_requests WHERE code = ?1 AND expires > ?2 AND approved IS NULL"#,
                code,
                now
            )
            .fetch_optional(self.inner.db.read())
            .await?
        } else {
            None
        };
        let Some(row) = row else { return Err(self.wrong_code(viewer, counted, at)) };
        drop(counted);
        Ok(QuickConnectWaiting {
            id: row.id,
            app: row.app,
            version: row.version,
            device: row.device,
            address: row.address,
            path_home: row.path_home,
            created: row.created,
            expires: row.expires,
            now,
        })
    }

    /// Approves the request `request` waiting with `code` (as looked up) as
    /// `profile`, one of
    /// `viewer`'s account's, with `profile`'s PIN where switching to it
    /// from `viewer`'s profile would ask for it
    /// (accounts.md#switching-profile). Its app then signs in as that
    /// profile. A code that isn't waiting counts as wrong, as it does
    /// looked up. Answers who it signs in as.
    pub async fn approve_quick_connect(
        &self,
        viewer: &SessionViewer,
        request: Uuid,
        code: &str,
        profile: Uuid,
        pin: Option<&str>,
    ) -> Result<Me, AccountsError> {
        if !self.quick_connect_on().await? {
            return Err(AccountsError::Forbidden(Forbid::QuickConnectOff));
        }
        let target =
            self.profile_row(profile).await?.filter(|p| p.account == viewer.account).ok_or(AccountsError::NotFound)?;
        let (counted, at) = self.count_code(viewer)?;
        let code = normalize_code(code);
        let now = self.now();
        let waiting = is_code(&code)
            && sqlx::query_scalar!(
                "SELECT COUNT(*) FROM quick_connect_requests
                 WHERE id = ?1 AND code = ?2 AND expires > ?3 AND approved IS NULL",
                request,
                code,
                now
            )
            .fetch_one(self.inner.db.read())
            .await?
                > 0;
        if !waiting {
            return Err(self.wrong_code(viewer, counted, at));
        }
        drop(counted);
        if self.asks_pin(viewer, &target).await? {
            self.right_pin(target.id, pin).await?;
        }
        let now = self.now();
        let waits_until = now + ms(APPROVED_WAITS);
        let mut tx = self.inner.db.write().await?;
        // The session approving still signed in, checked in the write:
        // signing out everywhere meanwhile ends this approval too.
        let signed_in = sqlx::query_scalar!("SELECT COUNT(*) FROM sessions WHERE id = ?1", viewer.session)
            .fetch_one(&mut *tx)
            .await?;
        if signed_in == 0 {
            return Err(AccountsError::NotFound);
        }
        // Approved once only, and only while it's waiting: two approvals
        // at once leave one.
        let done = sqlx::query!(
            "UPDATE quick_connect_requests
             SET account_id = ?2, profile_id = ?3, approved_by = ?4, approved = ?5, expires = MAX(expires, ?6)
             WHERE id = ?7 AND code = ?1 AND expires > ?5 AND approved IS NULL",
            code,
            viewer.account,
            target.id,
            viewer.profile,
            now,
            waits_until,
            request
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if done == 0 {
            // It ended, or someone else approved it, since it was checked.
            return Err(AccountsError::CodeNotWaiting);
        }
        tx.commit().await?;
        tracing::info!(account = %viewer.account, profile = %target.id, "a Quick Connect code was approved");
        self.me(viewer.account, target.id).await?.ok_or(AccountsError::NotFound)
    }

    /// Undoes `viewer`'s approval of the request `request`: approved and
    /// not used yet (nor ended), the app never signs in with it; used,
    /// the app it signed in is ended, within [`UNDO_WITHIN`] of signing
    /// in. Only the profile that approved it, or the account's main
    /// profile, undoes it. Nothing to undo answers not found.
    pub async fn undo_quick_connect(&self, viewer: &SessionViewer, request: Uuid) -> Result<(), AccountsError> {
        let now = self.now();
        let signed_in_since = now - ms(UNDO_WITHIN);
        let mut tx = self.inner.db.write().await?;
        let waiting = sqlx::query!(
            "DELETE FROM quick_connect_requests
             WHERE id = ?1 AND account_id = ?2 AND approved IS NOT NULL AND (approved_by = ?3 OR ?4) AND expires > ?5",
            request,
            viewer.account,
            viewer.profile,
            viewer.main,
            now
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        // Used: the token it made has its id.
        let signed_in = sqlx::query!(
            "DELETE FROM jellyfin_tokens
             WHERE id = ?1 AND account_id = ?2 AND made_by = 'quick_connect' AND (approved_by = ?3 OR ?4)
                   AND created >= ?5",
            request,
            viewer.account,
            viewer.profile,
            viewer.main,
            signed_in_since
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if waiting + signed_in == 0 {
            return Err(AccountsError::NotFound);
        }
        tx.commit().await?;
        if signed_in > 0 {
            self.sign_ins_may_have_ended();
        }
        tracing::info!(account = %viewer.account, %request, "a Quick Connect approval was undone");
        Ok(())
    }

    /// Signs in the app whose request with `secret` was approved, on the
    /// device that asked (`device_id`, as its `Authorization` header names
    /// it): a Jellyfin token for the profile it was approved as, named
    /// after the app. The request is used up. Anything else (never asked,
    /// not approved yet, expired, used, another device) isn't found.
    pub async fn quick_connect_sign_in(
        &self,
        secret: &str,
        device_id: &str,
    ) -> Result<JellyfinSignedIn, AccountsError> {
        if !self.quick_connect_on().await? {
            return Err(AccountsError::Forbidden(Forbid::QuickConnectOff));
        }
        let Some(hash) = secret_hash(secret) else { return Err(AccountsError::NotFound) };
        let device_id = clean_device_id(device_id);
        let now = self.now();
        let mut tx = self.inner.db.write().await?;
        let row = sqlx::query!(
            r#"SELECT r.id AS "id: Uuid", r.app, r.device, r.device_id, r.version, r.address, r.path_home AS "path_home: bool",
                      r.account_id AS "account!: Uuid", r.profile_id AS "profile!: Uuid",
                      r.approved_by AS "approved_by!: Uuid",
                      a.disabled AS "disabled: bool", a.password_change_needed AS "password_change_needed: bool"
               FROM quick_connect_requests r JOIN accounts a ON a.id = r.account_id
               WHERE r.secret_hash = ?1 AND r.expires > ?2 AND r.approved IS NOT NULL"#,
            hash,
            now
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AccountsError::NotFound)?;
        if device_id.is_empty() || device_id != row.device_id {
            tracing::warn!(request = %row.id, "a Quick Connect secret was sent from another device, and refused");
            return Err(AccountsError::NotFound);
        }
        // Used once, whatever comes next.
        sqlx::query!("DELETE FROM quick_connect_requests WHERE id = ?1", row.id).execute(&mut *tx).await?;
        if row.disabled {
            tx.commit().await?;
            return Err(AccountsError::Conflict(Clash::Disabled));
        }
        if row.password_change_needed {
            tx.commit().await?;
            return Err(AccountsError::Forbidden(Forbid::PasswordChangeNeeded));
        }
        let app = AppDevice { app: row.app, device: row.device, device_id: row.device_id, version: row.version };
        let address = row.address.parse().ok();
        let made = MadeBy::QuickConnect { approved_by: row.approved_by };
        // The token takes the request's id, so the approval can be undone
        // after the app signed in too.
        let id = row.id;
        let (token, ended) = self
            .insert_jellyfin_token(&mut tx, id, row.account, row.profile, &app, address, row.path_home, made)
            .await?;
        tx.commit().await?;
        // The profile's least recently used, past the most it holds, ended.
        if ended > 0 {
            self.sign_ins_may_have_ended();
        }
        tracing::info!(account = %row.account, token = %id, "an app signed in through Quick Connect");
        let me = self.me(row.account, row.profile).await?.ok_or(AccountsError::NotFound)?;
        Ok(JellyfinSignedIn { token, id, me })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_six_digits_as_typed() {
        assert_eq!(normalize_code("123 456"), "123456");
        assert_eq!(normalize_code("123-456"), "123456");
        assert!(is_code("012345"));
        assert!(!is_code("12345"));
        assert!(!is_code("1234567"));
        assert!(!is_code("١٢٣٤٥٦"), "other digits aren't codes");
    }

    #[test]
    fn starts_count_against_an_ipv6_addresss_64() {
        let key = |a: &str| starts_key(Some(a.parse().unwrap()));
        assert_eq!(key("2001:db8:1:2:aaaa::1"), key("2001:db8:1:2:bbbb::9"));
        assert_ne!(key("2001:db8:1:2::1"), key("2001:db8:1:3::1"));
        assert_eq!(key("::ffff:192.0.2.7"), key("192.0.2.7"));
        assert_eq!(starts_key(None), None);
    }

    #[test]
    fn waiting_codes_are_counted_by_network() {
        let network = |a: &str| network_of(Some(a.parse().unwrap()));
        assert_eq!(network("203.0.113.7"), "203.0.113.0/24");
        assert_eq!(network("203.0.113.7"), network("203.0.113.200"));
        assert_ne!(network("203.0.113.7"), network("203.0.114.7"));
        assert_eq!(network("::ffff:203.0.113.7"), "203.0.113.0/24");
        assert_eq!(network("2001:db8:1:2::1"), "2001:db8:1::/48");
        assert_eq!(network("2001:db8:1:2::1"), network("2001:db8:1:ffff::9"));
        assert_ne!(network("2001:db8:1::1"), network("2001:db8:2::1"));
        assert_eq!(network_of(None), "");
        assert!(local("192.168.1.5".parse().unwrap()));
        assert!(local("fd00::1".parse().unwrap()));
        assert!(!local("203.0.113.7".parse().unwrap()));
        assert!(
            !local("fd7a:115c:a1e0::5".parse().unwrap()) && !local("100.101.102.103".parse().unwrap()),
            "a tailnet"
        );
    }

    #[test]
    fn secrets_are_read_in_any_case() {
        let secret = "AB".repeat(32);
        assert_eq!(secret_hash(&secret), secret_hash(&secret.to_ascii_lowercase()));
        assert_eq!(secret_hash("AB"), None);
        assert_eq!(secret_hash(&"ZZ".repeat(32)), None);
    }
}
