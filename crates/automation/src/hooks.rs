//! Radarr's and Sonarr's webhooks
//! ([automation.md](../../../specs/automation.md#security)). Each
//! connection has its own key, 128 bits the server makes, in the address
//! the service calls (`/api/v1/automation/hooks/{connection}/{key}`): made
//! when an administrator first asks for the address, made again when they
//! ask for a new one, and gone with the connection. A call with the right
//! key only marks the connection due a read of its API; what it says is
//! never read, so a forged one costs no more than a read.
//!
//! The reads are made by what takes [`Hooks::take_due`]: calls that come
//! while it reads are gathered into the next.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use context::Context;
use db::{Db, DbError};
use tokio::sync::Notify;
use uuid::Uuid;

/// A key's length in bytes: 128 bits.
pub const KEY_LENGTH: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum HookError {
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sqlx::Error> for HookError {
    fn from(err: sqlx::Error) -> Self {
        Self::Db(DbError::Sql(err))
    }
}

/// The webhooks' keys, and the connections due a read. Cheap to clone.
#[derive(Clone)]
pub struct Hooks {
    inner: Arc<Inner>,
}

struct Inner {
    context: Context,
    db: Db,
    due: Mutex<BTreeSet<Uuid>>,
    prompted: Notify,
}

impl Hooks {
    pub fn new(context: Context, db: Db) -> Self {
        let inner = Inner { context, db, due: Mutex::new(BTreeSet::new()), prompted: Notify::new() };
        Self { inner: Arc::new(inner) }
    }

    /// The connection's key, as it goes in the address (32 hexadecimal
    /// digits), made if it has none. The caller checks the connection is
    /// one a webhook is for.
    pub async fn key(&self, connection: Uuid) -> Result<String, HookError> {
        if let Some(kept) = self.kept(connection).await? {
            return Ok(hex(&kept));
        }
        let made = self.inner.context.now_ms();
        let key = self.new_key();
        let mut tx = self.inner.db.write().await?;
        // Another ask may have made one meanwhile: the first made stays.
        sqlx::query!(
            "INSERT INTO automation_hooks (connection_id, key, made) VALUES (?1, ?2, ?3)
             ON CONFLICT (connection_id) DO NOTHING",
            connection,
            key,
            made,
        )
        .execute(&mut *tx)
        .await?;
        let kept = sqlx::query_scalar!("SELECT key FROM automation_hooks WHERE connection_id = ?1", connection)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(hex(&kept))
    }

    async fn kept(&self, connection: Uuid) -> Result<Option<Vec<u8>>, HookError> {
        Ok(sqlx::query_scalar!("SELECT key FROM automation_hooks WHERE connection_id = ?1", connection)
            .fetch_optional(self.inner.db.read())
            .await?)
    }

    /// Makes the connection's key again: the address with the old one
    /// stops working.
    pub async fn renew(&self, connection: Uuid) -> Result<String, HookError> {
        let made = self.inner.context.now_ms();
        let key = self.new_key();
        let mut tx = self.inner.db.write().await?;
        sqlx::query!(
            "INSERT INTO automation_hooks (connection_id, key, made) VALUES (?1, ?2, ?3)
             ON CONFLICT (connection_id) DO UPDATE SET key = excluded.key, made = excluded.made",
            connection,
            key,
            made,
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(hex(&key))
    }

    /// A webhook came for `connection` with `key`: if the key is the
    /// connection's, the connection is due a read, and `true`. Compared in
    /// constant time; anything but 32 hexadecimal digits is no key.
    pub async fn received(&self, connection: Uuid, key: &str) -> Result<bool, HookError> {
        let Some(given) = unhex(key) else { return Ok(false) };
        let Some(kept) = self.kept(connection).await? else { return Ok(false) };
        if !same(&given, &kept) {
            return Ok(false);
        }
        self.prompt(connection);
        Ok(true)
    }

    /// Marks `connection` due a read.
    pub fn prompt(&self, connection: Uuid) {
        self.due().insert(connection);
        self.inner.prompted.notify_one();
    }

    /// The connections due a read, once there's at least one: those
    /// prompted since the last call, each once, however often.
    pub async fn take_due(&self) -> Vec<Uuid> {
        loop {
            let prompted = self.inner.prompted.notified();
            let due: Vec<Uuid> = std::mem::take(&mut *self.due()).into_iter().collect();
            if !due.is_empty() {
                return due;
            }
            prompted.await;
        }
    }

    fn due(&self) -> std::sync::MutexGuard<'_, BTreeSet<Uuid>> {
        self.inner.due.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn new_key(&self) -> Vec<u8> {
        let mut key = vec![0; KEY_LENGTH];
        self.inner.context.random().fill(&mut key);
        key
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A key as the address gives it: exactly [`KEY_LENGTH`] bytes as
/// hexadecimal digits.
fn unhex(text: &str) -> Option<[u8; KEY_LENGTH]> {
    if text.len() != KEY_LENGTH * 2 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut key = [0; KEY_LENGTH];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(key)
}

/// Whether `given` is `kept`, taking as long whichever bytes differ.
fn same(given: &[u8; KEY_LENGTH], kept: &[u8]) -> bool {
    if kept.len() != KEY_LENGTH {
        return false;
    }
    given.iter().zip(kept).fold(0u8, |differ, (a, b)| differ | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_32_hexadecimal_digits_and_nothing_else() {
        let key = [0xab; KEY_LENGTH];
        assert_eq!(unhex(&hex(&key)), Some(key));
        assert_eq!(unhex(&hex(&key).to_uppercase()), Some(key));
        assert_eq!(unhex(&hex(&key)[1..]), None);
        assert_eq!(unhex(&format!("{}0", hex(&key))), None);
        assert_eq!(unhex(&"zz".repeat(KEY_LENGTH)), None);
        assert_eq!(unhex("ééééééééééééééééé"), None, "not ASCII, though 32 bytes or more");
        assert_eq!(unhex(&format!("+{}", "a".repeat(31))), None, "a sign isn't a digit");
    }

    #[test]
    fn keys_compare_whole() {
        let key = [7; KEY_LENGTH];
        assert!(same(&key, &key));
        let mut other = key;
        other[15] = 8;
        assert!(!same(&key, &other));
        assert!(!same(&key, &key[..15]));
    }
}
