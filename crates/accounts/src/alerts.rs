//! Account security events. The notification worker handles delivery.
use super::{
    ATTEMPTS_WINDOW, Accounts, AccountsError, FAILURES_ACROSS_NAMES, FAILURES_FROM_ALL, FAILURES_FROM_AN_ADDRESS,
    limits::Window, two_step,
};
use sha2::{Digest, Sha256};
use std::{net::IpAddr, time::Duration};
use uuid::Uuid;

/// How long failures stay quiet before the same ones are told again.
const TOLD_FOR: Duration = Duration::from_secs(60 * 60);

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

    pub(crate) async fn remember(
        &self,
        tx: &mut sqlx::SqliteConnection,
        account: Uuid,
        marker: &str,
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
        if new {
            self.notify(tx, account).await?;
        } else {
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
         AND NOT EXISTS (SELECT 1 FROM sessions WHERE account_id = ?1 AND sign_in_device = device)
         AND NOT EXISTS (SELECT 1 FROM jellyfin_tokens WHERE account_id = ?1 AND sign_in_device = device)",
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
    FromAnAddress(Uuid),
    FromAll(Uuid),
    AcrossNames(IpAddr),
    Codes(Uuid),
}

// Reservations in the sign-in limits include checks still running.
// Only completed failures can trigger a notice.
pub(crate) struct Failures {
    pub(crate) local: Window<(Uuid, Option<IpAddr>)>,
    all: Window<Uuid>,
    across: Window<IpAddr>,
    pub(crate) codes: Window<Uuid>,
    told: Window<Alert>,
}

impl Default for Failures {
    fn default() -> Self {
        Self {
            local: Window::new(ATTEMPTS_WINDOW, FAILURES_FROM_AN_ADDRESS),
            all: Window::new(ATTEMPTS_WINDOW, FAILURES_FROM_ALL),
            across: Window::new(ATTEMPTS_WINDOW, FAILURES_ACROSS_NAMES),
            codes: Window::new(ATTEMPTS_WINDOW, two_step::WRONG_CODES),
            told: Window::new(TOLD_FOR, 1),
        }
    }
}

impl Failures {
    /// Whether to tell of `alert`: once, until it's been quiet for
    /// [`TOLD_FOR`]. Someone who keeps guessing would otherwise fill the
    /// inbox, and use up the pushes and emails a new sign-in needs.
    fn tell(&mut self, alert: Alert, now: Duration) -> bool {
        let told = self.told.wait(&alert, now).is_some();
        self.told.forget(&alert);
        self.told.count(alert, now);
        !told
    }
}

impl Accounts {
    pub(crate) fn wrong_password(&self, account: Option<Uuid>, address: Option<IpAddr>, across: Option<IpAddr>) {
        let (personal, spray) = {
            let mut attempts = self.attempts();
            let failures = &mut attempts.failures;
            let at = self.elapsed();
            let personal = account.filter(|&id| {
                let local = failures.local.reached((id, address), at) && failures.tell(Alert::FromAnAddress(id), at);
                let all = failures.all.reached(id, at) && failures.tell(Alert::FromAll(id), at);
                local || all
            });
            let across =
                across.is_some_and(|ip| failures.across.reached(ip, at) && failures.tell(Alert::AcrossNames(ip), at));
            (personal, across)
        };
        if personal.is_some() || spray {
            // Waiting for the writer only for a known name would give it
            // away. Finish the write even if the request goes away.
            let db = self.inner.db.clone();
            let now = self.now();
            tokio::spawn(async move {
                if let Err(err) = Self::queue_attack(&db, personal, now).await {
                    tracing::warn!("couldn't queue a sign-in alert: {err}");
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
        let tell = {
            let mut attempts = self.attempts();
            let (failures, at) = (&mut attempts.failures, self.elapsed());
            failures.codes.reached(account, at) && failures.tell(Alert::Codes(account), at)
        };
        if tell {
            security(tx, account, "account_attacked", self.now()).await?;
        }
        Ok(())
    }
}
