//! What the `cast` part keeps (casting.md): the casting switch, devices
//! added by address, and AirPlay pairings, sealed with a key derived from
//! `secret.key` (ops.md#keys). A pairing's keys never leave this module but
//! to pair-verify with its device: the listing has names and times only.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;

use context::Random;
use db::{Db, DbError};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::airplay::pairing::Paired;
use crate::devices::{Found, Protocol};

/// What the key that seals pairings is derived for: a new purpose, or a new
/// way of sealing, gets a new name, so no key is used for two.
const PURPOSE: &[u8] = b"bosh cast: airplay pairings, XChaCha20-Poly1305, v1";
/// Longest pairing id kept: a device's are a UUID or six bytes in hex.
const PAIRING_ID_AT_MOST: usize = 64;
/// An Ed25519 public key.
const PUBLIC_KEY_LEN: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Sql(#[from] sqlx::Error),
}

/// The key pairings are sealed with. Never printed, and wiped when dropped.
pub struct Sealer(seal::Sealer);

impl Sealer {
    pub fn derive(secret_key: &[u8; 32]) -> Self {
        Self(seal::Sealer::derive(secret_key, PURPOSE))
    }

    /// Seals `paired` as device `device_id`'s pairing: only that device's
    /// opens again.
    fn seal(&self, random: &dyn Random, device_id: &str, paired: &Paired) -> (Vec<u8>, Vec<u8>) {
        let mut plain = Zeroizing::new(Vec::with_capacity(1 + paired.id.len() + PUBLIC_KEY_LEN));
        // The id's length, the id, the key.
        plain.push(u8::try_from(paired.id.len()).unwrap_or(u8::MAX));
        plain.extend_from_slice(paired.id.as_bytes());
        plain.extend_from_slice(&paired.public_key);
        let sealed = self.0.seal(random, device_id.as_bytes(), &plain);
        (sealed.nonce, sealed.sealed)
    }

    /// Opens device `device_id`'s pairing; `None` when it was sealed with
    /// another `secret.key`, changed, or moved to another device.
    fn open(&self, device_id: &str, nonce: &[u8], sealed: &[u8]) -> Option<Paired> {
        let plain = self.0.open_parts(device_id.as_bytes(), nonce, sealed)?;
        let (&len, rest) = plain.split_first()?;
        let len = usize::from(len);
        if len > PAIRING_ID_AT_MOST || rest.len() != len + PUBLIC_KEY_LEN {
            return None;
        }
        let id = std::str::from_utf8(&rest[..len]).ok()?.to_owned();
        Some(Paired { id, public_key: rest[len..].to_vec() })
    }
}

impl std::fmt::Debug for Sealer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sealer(…)")
    }
}

/// A pairing, as the administrators' list shows it: no keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairing {
    pub device_id: String,
    pub name: String,
    /// Milliseconds since 1970.
    pub paired: i64,
}

/// A device an administrator added by address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Added {
    pub id: Uuid,
    pub found: Found,
    pub added: i64,
}

/// The household's accounts: those marked home, and the owner's, which
/// always is (casting.md#who-may-cast). None that's disabled.
pub async fn home_accounts(db: &Db) -> Result<Vec<Uuid>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "account: Uuid" FROM accounts a
           WHERE disabled = 0
             AND (home = 1 OR EXISTS (SELECT 1 FROM profiles p WHERE p.account_id = a.id AND p.role = 1))"#
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(|r| r.account).collect())
}

/// A profile's name, and whether it's an administrator's (an owner's or
/// an administrator's role): what its cast of a channel is named by to
/// whoever it takes a connection from.
pub async fn profile_name(db: &Db, profile: Uuid) -> Result<(String, bool), StoreError> {
    let (name, role): (String, i64) =
        sqlx::query_as("SELECT name, role FROM profiles WHERE id = ?1").bind(profile).fetch_one(db.read()).await?;
    Ok((name, matches!(role, 1 | 2)))
}

/// The profiles that may still use the server: none of an account that's
/// disabled or deleted, nor one deleted itself.
pub async fn profiles_in_use(db: &Db) -> Result<Vec<Uuid>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT p.id AS "id: Uuid" FROM profiles p JOIN accounts a ON a.id = p.account_id WHERE a.disabled = 0"#
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(|r| r.id).collect())
}

/// The profiles of the household's accounts ([`home_accounts`]).
pub async fn household(db: &Db) -> Result<Vec<Uuid>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT p.id AS "id: Uuid" FROM profiles p JOIN accounts a ON a.id = p.account_id
           WHERE a.disabled = 0
             AND (a.home = 1 OR EXISTS (SELECT 1 FROM profiles o WHERE o.account_id = a.id AND o.role = 1))"#
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows.into_iter().map(|r| r.id).collect())
}

pub async fn casting(db: &Db) -> Result<bool, StoreError> {
    let row = sqlx::query!(r#"SELECT casting AS "casting: bool" FROM cast_settings WHERE id = 1"#)
        .fetch_one(db.read())
        .await?;
    Ok(row.casting)
}

pub async fn set_casting(db: &Db, on: bool) -> Result<(), StoreError> {
    let mut tx = db.write().await?;
    sqlx::query!("UPDATE cast_settings SET casting = ?1 WHERE id = 1", on).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn added(db: &Db) -> Result<Vec<Added>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: Uuid", address, protocol, device_id, name, model, added
           FROM cast_devices ORDER BY name COLLATE NOCASE, added"#
    )
    .fetch_all(db.read())
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let protocol = match row.protocol.as_str() {
                "cast" => Protocol::Cast,
                "airplay" => Protocol::AirPlay,
                _ => return None,
            };
            let address: SocketAddr = row.address.parse().ok()?;
            let found = Found { id: row.device_id, name: row.name, model: row.model, address, video: true, protocol };
            Some(Added { id: row.id, found, added: row.added })
        })
        .collect())
}

/// Keeps a device added by address, in place of one at its address before.
pub async fn add(db: &Db, id: Uuid, found: &Found, now: i64) -> Result<(), StoreError> {
    let (address, protocol) = (found.address.to_string(), found.protocol.word());
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO cast_devices (id, address, protocol, device_id, name, model, added)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (address) DO UPDATE SET protocol = excluded.protocol, device_id = excluded.device_id,
             name = excluded.name, model = excluded.model",
        id,
        address,
        protocol,
        found.id,
        found.name,
        found.model,
        now
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// A device added by address that a look found at another: its row, and
/// the address it was found at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    pub id: Uuid,
    pub to: SocketAddr,
}

/// Keeps the devices added by address at the addresses a look found them
/// at since, together, so two that swapped addresses are both kept. One
/// whose new address another device added by address keeps (one that
/// didn't move, or another that moved there too) stays where it was: the
/// rows that stayed. The last of several moves of one row counts.
pub async fn move_added(db: &Db, moved: &[Moved]) -> Result<Vec<Uuid>, StoreError> {
    let mut tx = db.write().await?;
    let rows = sqlx::query!(r#"SELECT id AS "id!: Uuid", address FROM cast_devices"#).fetch_all(&mut *tx).await?;
    let now: HashMap<Uuid, String> = rows.into_iter().map(|r| (r.id, r.address)).collect();
    let mut wanted: HashMap<Uuid, String> = HashMap::new();
    for m in moved.iter().filter(|m| now.contains_key(&m.id)) {
        wanted.insert(m.id, m.to.to_string());
    }
    // Where each row ends: where it's wanted, unless that's held, until no
    // two rows meet. A row put back where it was may meet one that moved
    // there, which goes back too; each round puts one back at least, so
    // it ends, with rows back where they were, which never meet.
    let mut end: HashMap<Uuid, String> = now.clone();
    end.extend(wanted.iter().map(|(id, to)| (*id, to.clone())));
    loop {
        let mut by_address: HashMap<&str, Vec<Uuid>> = HashMap::new();
        for (id, address) in &end {
            by_address.entry(address.as_str()).or_default().push(*id);
        }
        let mut back: Vec<Uuid> = Vec::new();
        for ids in by_address.values().filter(|ids| ids.len() > 1) {
            // Those that moved there go back: a row that stayed keeps it.
            back.extend(ids.iter().filter(|id| end[*id] != now[*id]));
        }
        if back.is_empty() {
            break;
        }
        for id in back {
            end.insert(id, now[&id].clone());
        }
    }
    let changed: Vec<(Uuid, &String)> =
        end.iter().filter(|(id, to)| now[*id] != **to).map(|(id, to)| (*id, to)).collect();
    // Out of the way first, so the moves don't meet each other's old rows.
    for (id, _) in &changed {
        let aside = format!("moving:{id}");
        sqlx::query!("UPDATE cast_devices SET address = ?1 WHERE id = ?2", aside, id).execute(&mut *tx).await?;
    }
    for (id, to) in &changed {
        sqlx::query!("UPDATE cast_devices SET address = ?1 WHERE id = ?2", to, id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    let mut stayed: Vec<Uuid> = wanted.iter().filter(|(id, to)| end[*id] != **to).map(|(id, _)| *id).collect();
    stayed.sort();
    Ok(stayed)
}

/// Forgets a device added by address: whether there was one.
pub async fn forget_added(db: &Db, id: Uuid) -> Result<bool, StoreError> {
    let mut tx = db.write().await?;
    let done = sqlx::query!("DELETE FROM cast_devices WHERE id = ?1", id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(done.rows_affected() > 0)
}

pub async fn pairings(db: &Db) -> Result<Vec<Pairing>, StoreError> {
    let rows = sqlx::query!("SELECT device_id, name, paired FROM cast_airplay_pairings ORDER BY name COLLATE NOCASE")
        .fetch_all(db.read())
        .await?;
    Ok(rows.into_iter().map(|r| Pairing { device_id: r.device_id, name: r.name, paired: r.paired }).collect())
}

/// Only ids whose pairing a cast could use with this server's key.
pub(crate) async fn usable_pairings(db: &Db, sealer: &Sealer) -> Result<HashSet<String>, StoreError> {
    let rows = sqlx::query!("SELECT device_id, nonce, sealed FROM cast_airplay_pairings").fetch_all(db.read()).await?;
    Ok(rows
        .into_iter()
        .filter(|r| sealer.open(&r.device_id, &r.nonce, &r.sealed).is_some())
        .map(|r| r.device_id)
        .collect())
}

/// Device `device_id`'s pairing, opened. One that can't be opened (another
/// `secret.key`) is as none: the device is paired again.
pub async fn pairing(db: &Db, sealer: &Sealer, device_id: &str) -> Result<Option<Paired>, StoreError> {
    let row = sqlx::query!("SELECT nonce, sealed FROM cast_airplay_pairings WHERE device_id = ?1", device_id)
        .fetch_optional(db.read())
        .await?;
    Ok(row.and_then(|row| sealer.open(device_id, &row.nonce, &row.sealed)))
}

/// Keeps a new pairing with the device, in place of any before it.
pub async fn save_pairing(
    db: &Db,
    sealer: &Sealer,
    random: &dyn Random,
    device_id: &str,
    name: &str,
    paired: &Paired,
    now: i64,
) -> Result<(), StoreError> {
    let (nonce, sealed) = sealer.seal(random, device_id, paired);
    let mut tx = db.write().await?;
    sqlx::query!(
        "INSERT INTO cast_airplay_pairings (device_id, name, nonce, sealed, paired) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (device_id) DO UPDATE SET name = excluded.name, nonce = excluded.nonce,
             sealed = excluded.sealed, paired = excluded.paired",
        device_id,
        name,
        nonce,
        sealed,
        now
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Forgets device `device_id`'s pairing: whether there was one.
pub async fn forget_pairing(db: &Db, device_id: &str) -> Result<bool, StoreError> {
    let mut tx = db.write().await?;
    let done =
        sqlx::query!("DELETE FROM cast_airplay_pairings WHERE device_id = ?1", device_id).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Counting;
    impl Random for Counting {
        fn fill(&self, bytes: &mut [u8]) {
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = i as u8;
            }
        }
    }

    fn paired() -> Paired {
        Paired { id: "4D7EC5E8-2B37-4F4B-9C9B-2B1F1A2E8C11".into(), public_key: vec![9; 32] }
    }

    #[test]
    fn a_pairing_opens_only_for_its_device_and_key() {
        let sealer = Sealer::derive(&[1; 32]);
        let (nonce, sealed) = sealer.seal(&Counting, "aabbccddeeff", &paired());
        assert_eq!(sealer.open("aabbccddeeff", &nonce, &sealed), Some(paired()));
        assert!(!sealed.windows(32).any(|w| w == [9; 32]), "the key isn't stored in the clear");
        assert_eq!(sealer.open("ffeeddccbbaa", &nonce, &sealed), None, "moved to another device");
        assert_eq!(Sealer::derive(&[2; 32]).open("aabbccddeeff", &nonce, &sealed), None, "another secret.key");
        let mut changed = sealed.clone();
        changed[0] ^= 1;
        assert_eq!(sealer.open("aabbccddeeff", &nonce, &changed), None, "changed");
        assert_eq!(format!("{sealer:?} {:?}", paired()), "Sealer(…) Paired(…)");
    }

    async fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = db::migrated(&dir.path().join("bosh.db")).await;
        (dir, db)
    }

    #[tokio::test]
    async fn casting_is_off_until_turned_on() {
        let (_dir, db) = db().await;
        assert!(!casting(&db).await.unwrap());
        set_casting(&db, true).await.unwrap();
        assert!(casting(&db).await.unwrap());
    }

    #[tokio::test]
    async fn pairings_are_kept_replaced_listed_without_keys_and_forgotten() {
        let (_dir, db) = db().await;
        let sealer = Sealer::derive(&[1; 32]);
        save_pairing(&db, &sealer, &Counting, "aabb", "Den", &paired(), 1).await.unwrap();
        let again = Paired { public_key: vec![3; 32], ..paired() };
        save_pairing(&db, &sealer, &Counting, "aabb", "Den TV", &again, 2).await.unwrap();
        assert_eq!(pairing(&db, &sealer, "aabb").await.unwrap(), Some(again));
        assert_eq!(
            pairings(&db).await.unwrap(),
            [Pairing { device_id: "aabb".into(), name: "Den TV".into(), paired: 2 }]
        );
        assert_eq!(pairing(&db, &Sealer::derive(&[2; 32]), "aabb").await.unwrap(), None);
        assert!(forget_pairing(&db, "aabb").await.unwrap());
        assert!(!forget_pairing(&db, "aabb").await.unwrap());
        assert_eq!(pairing(&db, &sealer, "aabb").await.unwrap(), None);
    }

    #[tokio::test]
    async fn devices_added_by_address_are_kept_once_per_address() {
        let (_dir, db) = db().await;
        let tv = Found {
            id: "tv".into(),
            name: "Den".into(),
            model: Some("Chromecast".into()),
            address: "192.0.2.20:8009".parse().unwrap(),
            video: true,
            protocol: Protocol::Cast,
        };
        let id = Uuid::from_u128(1);
        add(&db, id, &tv, 5).await.unwrap();
        add(&db, Uuid::from_u128(2), &Found { name: "Den TV".into(), ..tv.clone() }, 6).await.unwrap();
        let kept = added(&db).await.unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].id, kept[0].found.name.as_str(), kept[0].added), (id, "Den TV", 5));
        assert!(forget_added(&db, id).await.unwrap());
        assert!(added(&db).await.unwrap().is_empty());
    }
}
