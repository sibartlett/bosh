//! Only a resolved read returns personal keys. They never enter Settings.
use std::collections::HashMap;

use seal::{Sealed, Sealer};
use zeroize::Zeroizing;

use super::{Accounts, AccountsError, Edit, Layer, TokenViewer, Uuid, Value};

const PURPOSE: &[u8] = b"bosh accounts: Moonfin personal keys, XChaCha20-Poly1305, v1";
const FIELDS: [&str; 2] = ["tmdbApiKey", "mdblistApiKey"];

fn binding(profile: Uuid, target: &str, field: &str) -> String {
    format!("{profile}/{target}/{field}")
}

struct Key {
    target: &'static str,
    field: &'static str,
    value: Zeroizing<String>,
}

#[derive(Default)]
pub struct Keys(Vec<Key>);

impl Keys {
    /// Take only direct profile properties, before ordinary projection.
    pub fn extract(&mut self, target: &'static str, source: &mut Layer) -> Option<()> {
        for field in FIELDS {
            let value = match source.remove(field) {
                None | Some(Value::Null) => continue,
                Some(Value::String(s)) => Zeroizing::new(s),
                _ => return None,
            };
            if value.trim().is_empty() || *value == "null" {
                continue;
            }
            if value.len() > 2048
                || !value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
                || crate::session_hash(&value).is_some()
            {
                return None;
            }
            self.0.push(Key { target, field, value });
        }
        Some(())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub struct Resets(HashMap<String, i64>);

pub enum KeyChange {
    Save(Keys, Resets),
    Clear(&'static str),
    Reset,
}

async fn resets<'e>(db: impl sqlx::SqliteExecutor<'e>, profile: Uuid) -> Result<Resets, AccountsError> {
    let rows = sqlx::query!("SELECT target, generation FROM moonbase_resets WHERE profile_id = ?1", profile)
        .fetch_all(db)
        .await?;
    Ok(Resets(rows.into_iter().map(|row| (row.target, row.generation)).collect()))
}

impl Accounts {
    pub(crate) fn moonbase_key(&self, secret: &[u8; 32]) {
        let _ = self.inner.moonbase_sealer.set(Sealer::derive(secret, PURPOSE));
    }

    /// Capture before consuming a potentially slow request body.
    pub async fn moonbase_resets(&self, token: &TokenViewer) -> Result<Resets, AccountsError> {
        resets(self.inner.db.read(), token.profile).await
    }
}

impl Edit<'_> {
    async fn sealed_keys(&mut self) -> Result<HashMap<(String, String), Sealed>, AccountsError> {
        let profile = self.token.profile;
        let rows =
            sqlx::query!("SELECT target, field, nonce, sealed FROM moonbase_keys WHERE profile_id = ?1", profile)
                .fetch_all(&mut *self.tx)
                .await?;
        Ok(rows.into_iter().map(|r| ((r.target, r.field), Sealed { nonce: r.nonce, sealed: r.sealed })).collect())
    }

    /// Recheck at delivery under the same lock as reset and revocation.
    /// An unreadable override must never expose the global key instead.
    pub async fn resolved_keys(mut self, device: &str) -> Result<Layer, AccountsError> {
        let saved = self.sealed_keys().await?;
        self.accounts.moonbase_viewer(&self.token, self.presented).await?;
        let mut result = Layer::new();
        let Some(sealer) = self.accounts.inner.moonbase_sealer.get() else { return Ok(result) };
        for field in FIELDS {
            for target in [device, "global"] {
                let Some(row) = saved.get(&(target.to_owned(), field.to_owned())) else { continue };
                let aad = binding(self.token.profile, target, field);
                if let Some(plain) = sealer.open(aad.as_bytes(), row)
                    && let Ok(value) = std::str::from_utf8(&plain)
                {
                    result.insert(field.to_owned(), Value::String(value.to_owned()));
                }
                break;
            }
        }
        Ok(result)
    }

    pub(super) async fn clear_keys(&mut self, device: Option<&str>) -> Result<bool, AccountsError> {
        let profile = self.token.profile;
        let target = device.unwrap_or("global");
        sqlx::query!(
            "INSERT INTO moonbase_resets (profile_id, target, generation) VALUES (?1, ?2, 1)
             ON CONFLICT(profile_id, target) DO UPDATE SET generation = generation + 1",
            profile,
            target
        )
        .execute(&mut *self.tx)
        .await?;
        let result = sqlx::query!(
            "DELETE FROM moonbase_keys WHERE profile_id = ?1 AND (?2 IS NULL OR target = ?2)",
            profile,
            device
        )
        .execute(&mut *self.tx)
        .await?;
        Ok(result.rows_affected() != 0)
    }

    /// None means a reset overtook the upload. Abort the whole save.
    pub(super) async fn save_keys(&mut self, keys: Keys, before: Resets) -> Result<Option<bool>, AccountsError> {
        if keys.is_empty() {
            return Ok(Some(false));
        }
        let profile = self.token.profile;
        let now = resets(&mut *self.tx, profile).await?;
        let reset = |target: &str| now.0.get(target) != before.0.get(target);
        if reset("global") || keys.0.iter().any(|k| reset(k.target)) {
            return Ok(None);
        }
        let saved = self.sealed_keys().await?;
        let sealer = self.accounts.inner.moonbase_sealer.get().ok_or(AccountsError::NoSecretKey)?;
        let mut changed = false;
        for Key { target, field, value } in keys.0 {
            let aad = binding(profile, target, field);
            if let Some(row) = saved.get(&(target.to_owned(), field.to_owned())) {
                // Preserve a recoverable copy if secret.key was lost or replaced.
                let old = sealer.open(aad.as_bytes(), row).ok_or(AccountsError::NoSecretKey)?;
                if crate::same(&old, value.as_bytes()) {
                    continue;
                }
            }
            let sealed = sealer.seal(self.accounts.inner.context.random(), aad.as_bytes(), value.as_bytes());
            sqlx::query!(
                "INSERT INTO moonbase_keys (profile_id, target, field, nonce, sealed) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(profile_id, target, field) DO UPDATE SET nonce = excluded.nonce, sealed = excluded.sealed",
                profile,
                target,
                field,
                sealed.nonce,
                sealed.sealed
            )
            .execute(&mut *self.tx)
            .await?;
            changed = true;
        }
        Ok(Some(changed))
    }
}
