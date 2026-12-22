//! Account security events. The notification worker handles delivery.
use super::{
    ATTEMPTS_WINDOW, Accounts, AccountsError, FAILURES_ACROSS_NAMES, FAILURES_FROM_ALL, FAILURES_FROM_AN_ADDRESS,
    limits::{Window, address_key},
    two_step,
};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, net::IpAddr, time::Duration};
use uuid::Uuid;

/// How long the same failures stay away before they're told again.
const QUIET_FOR: Duration = Duration::from_secs(60 * 60);
/// How long the same failures are told once at most, even if they go on.
const TOLD_FOR: Duration = Duration::from_secs(24 * 60 * 60);
/// How many addresses are told of in that time, for each account and
/// across names.
const ADDRESSES_TOLD: usize = 5;

/// The browser's description and a separate, random cookie. Neither
/// proves who is signing in. Never use the cookie to authorize a request.
#[derive(Clone, Default)]
pub struct UserAgent {
    pub(crate) text: String,
    marker: Option<String>,
}

impl std::fmt::Debug for UserAgent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("UserAgent").field(&self.text).finish()
    }
}

impl From<&str> for UserAgent {
    fn from(text: &str) -> Self {
        Self::new(text, None)
    }
}

impl UserAgent {
    pub fn new(text: &str, marker: Option<&str>) -> Self {
        let marker = marker.filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        Self { text: text.chars().take(256).collect(), marker: marker.map(str::to_owned) }
    }

    pub(crate) fn marker(&self, accounts: &Accounts) -> String {
        self.marker.clone().unwrap_or_else(|| accounts.hex::<16>())
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub enum SignInDevice {
    Browser(String),
    App(String),
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct NewSignIn {
    pub device: SignInDevice,
    pub address: String,
    pub path_home: Option<bool>,
    pub at: i64,
}

impl NewSignIn {
    async fn notify(&self, tx: &mut sqlx::SqliteConnection, account: Uuid) -> Result<(), AccountsError> {
        let detail = serde_json::to_string(self).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
        security(tx, account, &detail, self.at).await
    }

    /// Remembers the device by its `marker`, telling of one not seen
    /// lately, unless the account is only now being made on it.
    pub(crate) async fn remember(
        &self,
        tx: &mut sqlx::SqliteConnection,
        account: Uuid,
        marker: &str,
        new_account: bool,
    ) -> Result<Option<Vec<u8>>, AccountsError> {
        if marker.is_empty() {
            self.notify(tx, account).await?;
            return Ok(None);
        }
        let mut hash = Sha256::new();
        hash.update(account.as_bytes());
        hash.update([u8::from(matches!(self.device, SignInDevice::App(_)))]);
        hash.update(marker.as_bytes());
        let device = hash.finalize().to_vec();
        let cutoff = self.at - 90 * 86_400_000;
        sqlx::query!("DELETE FROM sign_in_devices WHERE seen<=?1", cutoff).execute(&mut *tx).await?;
        let new = sqlx::query!(
            "INSERT OR IGNORE INTO sign_in_devices(account,device,seen) VALUES(?1,?2,?3)",
            account,
            device,
            self.at
        )
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        if new && !new_account {
            self.notify(tx, account).await?;
        } else if !new {
            sqlx::query!("UPDATE sign_in_devices SET seen=?3 WHERE account=?1 AND device=?2", account, device, self.at)
                .execute(&mut *tx)
                .await?;
        }
        Ok(Some(device))
    }
}

/// Forgets the devices of sign-ins `account`'s people ended (`ended`, as
/// they were kept): a sign-in from one is new again, unless it's still
/// signed in. An ordinary sign-out keeps them.
pub(crate) async fn forget_devices(
    tx: &mut sqlx::SqliteConnection,
    account: Uuid,
    ended: impl IntoIterator<Item = Option<Vec<u8>>>,
) -> Result<(), AccountsError> {
    for device in ended.into_iter().flatten() {
        sqlx::query!(
            "DELETE FROM sign_in_devices WHERE account = ?1 AND device = ?2
             AND NOT EXISTS (SELECT 1 FROM sessions WHERE account_id = ?1 AND sign_in_device = ?2)
             AND NOT EXISTS (SELECT 1 FROM jellyfin_tokens WHERE account_id = ?1 AND sign_in_device = ?2)",
            account,
            device
        )
        .execute(&mut *tx)
        .await?;
    }
    Ok(())
}

/// Forgets every device of `account` but those still signed in.
pub(crate) async fn forget_ended_devices(tx: &mut sqlx::SqliteConnection, account: Uuid) -> Result<(), AccountsError> {
    sqlx::query!(
        "DELETE FROM sign_in_devices WHERE account = ?1
         AND NOT EXISTS (SELECT 1 FROM sessions WHERE account_id = ?1 AND sign_in_device = sign_in_devices.device)
         AND NOT EXISTS (SELECT 1 FROM jellyfin_tokens WHERE account_id = ?1 AND sign_in_device = sign_in_devices.device)",
        account
    )
    .execute(tx)
    .await?;
    Ok(())
}

async fn security(tx: &mut sqlx::SqliteConnection, account: Uuid, detail: &str, now: i64) -> Result<(), AccountsError> {
    sqlx::query!(
        "INSERT INTO notification_events(profile,kind,detail,since)
        SELECT id,'security',?2,?3 FROM profiles WHERE main AND account_id=?1",
        account,
        detail,
        now
    )
    .execute(tx)
    .await?;
    Ok(())
}

/// What a notice of repeated failures was about.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Alert {
    FromAnAddress(Uuid, Option<IpAddr>),
    FromAll(Uuid),
    AcrossNames(IpAddr),
    Codes(Uuid),
}

impl Alert {
    /// Whose addresses it counts among: an account's, or none for those
    /// across names. None at all when it isn't about an address.
    fn addresses_of(&self) -> Option<Option<Uuid>> {
        match self {
            Self::FromAnAddress(account, _) => Some(Some(*account)),
            Self::AcrossNames(_) => Some(None),
            Self::FromAll(_) | Self::Codes(_) => None,
        }
    }
}

/// Which notices were written, so someone who keeps guessing, or guesses
/// from many addresses, doesn't fill the inbox and use up the pushes and
/// emails a new sign-in needs.
struct Told {
    lately: Window<Alert>,
    /// When each was last told, in the last day.
    today: HashMap<Alert, Duration>,
}

/// A notice being written.
struct Telling {
    alert: Alert,
    /// When it was told before, in the last day.
    before: Option<Duration>,
}

impl Told {
    fn new() -> Self {
        Self { lately: Window::new(QUIET_FOR, 1), today: HashMap::new() }
    }

    /// Whether to tell of `alert` now, counting it as told.
    fn tell(&mut self, alert: Alert, now: Duration) -> Option<Telling> {
        let lately = self.lately.wait(&alert, now).is_some();
        self.lately.forget(&alert);
        self.lately.count(alert.clone(), now);
        self.today.retain(|_, at| now.saturating_sub(*at) < TOLD_FOR);
        let before = self.today.get(&alert).copied();
        if lately && before.is_some() {
            return None;
        }
        // One told today has its place among the addresses already.
        if before.is_none()
            && let Some(of) = alert.addresses_of()
            && self.today.keys().filter(|told| told.addresses_of() == Some(of)).count() >= ADDRESSES_TOLD
        {
            return None;
        }
        self.today.insert(alert.clone(), now);
        Some(Telling { alert, before })
    }

    /// `telling` wasn't written after all: the next failures tell again.
    fn forget(&mut self, telling: Telling) {
        self.lately.forget(&telling.alert);
        match telling.before {
            Some(at) => self.today.insert(telling.alert, at),
            None => self.today.remove(&telling.alert),
        };
    }
}

// Reservations in the sign-in limits include checks still running.
// Only completed failures can trigger a notice.
pub(crate) struct Failures {
    pub(crate) local: Window<(Uuid, Option<IpAddr>)>,
    all: Window<Uuid>,
    across: Window<IpAddr>,
    pub(crate) codes: Window<Uuid>,
    told: Told,
}

impl Default for Failures {
    fn default() -> Self {
        Self {
            local: Window::new(ATTEMPTS_WINDOW, FAILURES_FROM_AN_ADDRESS),
            all: Window::new(ATTEMPTS_WINDOW, FAILURES_FROM_ALL),
            across: Window::new(ATTEMPTS_WINDOW, FAILURES_ACROSS_NAMES),
            codes: Window::new(ATTEMPTS_WINDOW, two_step::WRONG_CODES),
            told: Told::new(),
        }
    }
}

impl Accounts {
    pub(crate) fn wrong_password(&self, account: Option<Uuid>, address: Option<IpAddr>, across: Option<IpAddr>) {
        let mut telling = Vec::new();
        let at = self.elapsed();
        {
            let mut alerts = Vec::new();
            let failures = &mut self.attempts().failures;
            if let Some(id) = account {
                if failures.local.reached((id, address), at) {
                    alerts.push(Alert::FromAnAddress(id, address_key(address)));
                }
                if failures.all.reached(id, at) {
                    alerts.push(Alert::FromAll(id));
                }
            }
            if let Some(ip) = across.filter(|&ip| failures.across.reached(ip, at)) {
                alerts.push(Alert::AcrossNames(ip));
            }
            telling.extend(alerts.into_iter().filter_map(|alert| failures.told.tell(alert, at)));
        }
        if !telling.is_empty() {
            let personal = account.filter(|_| telling.iter().any(|t| !matches!(t.alert, Alert::AcrossNames(_))));
            // Waiting for the writer only for a known name would give it
            // away. Finish the write even if the request goes away.
            let accounts = self.clone();
            let now = self.now();
            tokio::spawn(async move {
                if let Err(err) = Self::queue_attack(&accounts.inner.db, personal, now).await {
                    tracing::warn!("couldn't queue a sign-in alert: {err}");
                    let told = &mut accounts.attempts().failures.told;
                    telling.into_iter().for_each(|t| told.forget(t));
                }
            });
        }
    }

    async fn queue_attack(db: &db::Db, personal: Option<Uuid>, now: i64) -> Result<(), AccountsError> {
        let mut tx = db.write().await?;
        if let Some(id) = personal {
            security(&mut tx, id, "account_attacked", now).await?;
        }
        sqlx::query!(
            "INSERT INTO notification_events(profile,kind,since)
                SELECT id,'account_attacked',?1 FROM notification_admins",
            now
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn wrong_second_step(
        &self,
        tx: &mut sqlx::SqliteConnection,
        account: Uuid,
    ) -> Result<(), AccountsError> {
        let at = self.elapsed();
        let telling = {
            let failures = &mut self.attempts().failures;
            let reached = failures.codes.reached(account, at);
            reached.then(|| failures.told.tell(Alert::Codes(account), at)).flatten()
        };
        if let Some(telling) = telling
            && let Err(err) = security(tx, account, "account_attacked", self.now()).await
        {
            self.attempts().failures.told.forget(telling);
            return Err(err);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_that_go_on_are_told_daily_and_a_failed_write_again() {
        let mut told = Told::new();
        let alert = || Alert::FromAll(Uuid::from_u128(1));
        let minutes = |n: u64| Duration::from_secs(n * 60);
        let times: Vec<_> = (0..=192).filter(|n| told.tell(alert(), minutes(n * 15)).is_some()).collect();
        assert_eq!(times, [0, 96, 192], "each day's first");
        let at = minutes(193 * 15);
        assert!(told.tell(alert(), at).is_none());
        let again = told.tell(alert(), at + minutes(60)).expect("after an hour without");
        told.forget(again);
        assert!(told.tell(alert(), at + minutes(61)).is_some(), "it wasn't written");
    }

    #[test]
    fn five_addresses_a_day_are_told_counting_each_once_and_none_unwritten() {
        let mut told = Told::new();
        let from = |n: u8| Alert::FromAnAddress(Uuid::from_u128(1), Some(IpAddr::from([10, 0, 0, n])));
        let hours = |n: u64| Duration::from_secs(n * 60 * 60);
        for n in 0..8 {
            assert!(told.tell(from(1), hours(n)).is_some(), "one takes one place, however often it's back");
        }
        for n in 0..8 {
            let telling = told.tell(from(2), hours(8 + n)).unwrap();
            told.forget(telling);
        }
        for n in 2..=5 {
            assert!(told.tell(from(n), hours(16)).is_some());
        }
        assert!(told.tell(from(6), hours(16)).is_none());
        let across = Alert::AcrossNames([10, 0, 0, 6].into());
        assert!(told.tell(across, hours(16)).is_some(), "across names on their own");
        // One whose notice wasn't written keeps the place it had.
        let telling = told.tell(from(5), hours(18)).unwrap();
        told.forget(telling);
        assert!(told.tell(from(6), hours(18)).is_none());
        assert!(told.tell(from(5), hours(18)).is_some());
        // Those that go on keep their places past the day.
        for at in [30, 42] {
            for n in 1..=5 {
                assert!(told.tell(from(n), hours(at)).is_some());
            }
            assert!(told.tell(from(6), hours(at)).is_none());
        }
        assert!(told.tell(from(6), hours(66)).is_some(), "a day after");
    }
}
