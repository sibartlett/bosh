//! The keys a download's file is fetched at (playback.md#converted-downloads):
//! given at a check-in, for a day, and only as long as the sign-in that
//! checked in lasts. Only a key's hash is kept.

use std::path::PathBuf;

use db::DbError;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::progressive::ReaderAccess;
use super::{CHUNK_BYTES, Collect, Downloads, Size, parse_tracks};

/// A download reached by its key, for its file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keyed {
    pub id: Uuid,
    pub account: Uuid,
    pub profile: Uuid,
    pub work: Uuid,
    pub copy: Uuid,
    pub title: String,
    pub size: Size,
    /// The MP4.
    pub path: PathBuf,
    pub bytes: u64,
    /// The text subtitles beside it asked for, by track.
    pub subtitles: Vec<i64>,
    pub(super) file: Uuid,
    /// Its device has fetched from it before.
    pub(super) collecting: bool,
    /// The sign-in that checked in for the key: it opens nothing once that
    /// ends.
    pub sign_in: Option<Uuid>,
}

impl Keyed {
    /// A text subtitle track's WebVTT, when it's one the download asked for.
    pub fn subtitle_path(&self, downloads: &Downloads, track: i64) -> Option<PathBuf> {
        self.subtitles.contains(&track).then(|| downloads.subtitle_path(self.file, track))
    }
}

/// A prefix key names one immutable range of one device's attempt.
/// The hash covers the suffixes too. No raw credential is stored.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PrefixKey {
    pub account: Uuid,
    pub profile: Uuid,
    pub device: Uuid,
    pub download: Uuid,
    pub sign_in: Option<Uuid>,
    pub attempt: Uuid,
    pub bytes: u64,
}

/// How long a file's keyed address lasts, renewed by each check-in.
pub const KEY_LASTS_MS: i64 = 24 * 60 * 60 * 1000;
/// Keys a download's file stays open at, given at its last check-ins,
/// besides the newest: more than a device checks in while it fetches.
const KEYS_KEPT: i64 = 31;
/// A key's random part: 32 bytes in hex, as [`crate::Playback`]'s keys.
const RANDOM_LENGTH: usize = 64;
/// The sign-in's id after it, in hex.
const SIGN_IN_LENGTH: usize = 32;

/// A key's SHA-256: what's stored of it.
fn hash(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}

/// The sign-in a key was given to, by the id it ends with; none for one
/// that names none. `Err` when it isn't a key in form. The hash is of the
/// whole, so another id in its place makes it no key at all.
fn sign_in_of(key: &str) -> Result<Option<Uuid>, ()> {
    if !key.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return Err(());
    }
    match key.split_at_checked(RANDOM_LENGTH) {
        Some((_, "")) => Ok(None),
        Some((_, id)) if id.len() == SIGN_IN_LENGTH => Uuid::try_parse(id).map(Some).map_err(drop),
        _ => Err(()),
    }
}

impl Downloads {
    /// A new key for a download's file, lasting [`KEY_LASTS_MS`] and no
    /// longer than `sign_in`; the newest [`KEYS_KEPT`] given before stay
    /// good as they were, so a fetch under way goes on, and the rest go.
    pub(super) async fn new_key(
        &self,
        download: Uuid,
        sign_in: Option<Uuid>,
        now: i64,
        attempt: Uuid,
        prefix: Option<u64>,
    ) -> Result<String, DbError> {
        let mut key = self.inner.playback.new_key();
        if let Some(sign_in) = sign_in {
            key.push_str(&sign_in.simple().to_string());
        }
        key.push('.');
        key.push_str(&attempt.simple().to_string());
        if let Some(bytes) = prefix {
            key.push('.');
            key.push_str(&bytes.to_string());
        }
        let hash = hash(&key);
        let expires = now.saturating_add(KEY_LASTS_MS);
        let mut tx = self.db().write().await?;
        // The last few given stay good, so a fetch under way goes on; the
        // rest go.
        sqlx::query!(
            "DELETE FROM download_keys WHERE download_id = ?1 AND (expires <= ?2 OR hash NOT IN (
                 SELECT hash FROM download_keys WHERE download_id = ?1 ORDER BY expires DESC LIMIT ?3))",
            download,
            now,
            KEYS_KEPT
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "INSERT INTO download_keys (hash, download_id, expires) VALUES (?1, ?2, ?3)",
            hash,
            download,
            expires
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(key)
    }

    /// Optional alongside wait. If finalization wins the race, let the
    /// next check-in supply the complete file and its subtitles together.
    pub(super) async fn prefix(&self, access: ReaderAccess, download: Uuid, sign_in: Option<Uuid>) -> Option<Collect> {
        let reader = self.device_reader(access, download).await.ok()?;
        let manifest = reader.manifest().await.ok()?;
        let attempt = manifest.attempt?;
        let bytes = u64::try_from(manifest.hashes.len()).ok()?.checked_mul(CHUNK_BYTES)?;
        if manifest.size.is_some() || bytes == 0 || bytes > manifest.available {
            return None;
        }
        let now = self.now();
        Some(Collect {
            attempt,
            key: self.new_key(download, sign_in, now, attempt, Some(bytes)).await.ok()?,
            key_expires: now.saturating_add(KEY_LASTS_MS),
            bytes,
            chunk_bytes: CHUNK_BYTES,
            chunks: manifest.hashes,
            subtitles: Vec::new(),
        })
    }

    /// Checked again by the device reader on every piece. The download
    /// owns the destination for its lifetime, even across retries.
    pub async fn prefix_key(&self, key: &str) -> Option<PrefixKey> {
        let (credential, scope) = key.split_once('.')?;
        let sign_in = sign_in_of(credential).ok()?;
        let (attempt, bytes) = scope.split_once('.')?;
        let attempt = Uuid::try_parse(attempt).ok()?;
        let bytes = bytes.parse().ok()?;
        let hash = hash(key);
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT d.account_id AS "account!: Uuid", d.profile_id AS "profile!: Uuid",
                      d.device_id AS "device!: Uuid", d.id AS "download!: Uuid"
               FROM download_keys k JOIN downloads d ON d.id = k.download_id
               WHERE k.hash = ?1 AND k.expires > ?2 AND d.device_id IS NOT NULL"#,
            hash,
            now
        )
        .fetch_optional(self.db().read())
        .await
        .ok()??;
        Some(PrefixKey {
            account: row.account,
            profile: row.profile,
            device: row.device,
            download: row.download,
            sign_in,
            attempt,
            bytes,
        })
    }

    /// The download a key opens, while it lasts, with its file ready and
    /// its account enabled. Access isn't checked here: the caller checks
    /// that its sign-in holds, and the profile's access, and
    /// [`Downloads::refuse`]s it for that.
    pub async fn by_key(&self, key: &str) -> Result<Option<Keyed>, DbError> {
        // A key issued before attempt binding still opens its finished file.
        let (credential, attempt) = match key.split_once('.') {
            None => (key, None),
            Some((credential, id)) => {
                let Ok(id) = Uuid::try_parse(id) else { return Ok(None) };
                (credential, Some(id))
            }
        };
        let Ok(sign_in) = sign_in_of(credential) else { return Ok(None) };
        let hash = hash(key);
        let now = self.now();
        let row = sqlx::query!(
            r#"SELECT d.id AS "id!: Uuid", d.account_id AS "account!: Uuid", d.profile_id AS "profile!: Uuid",
                      d.work_id AS "work!: Uuid",
                      IFNULL(w.title, '') AS "title!: String", d.size, d.subtitles, d.state,
                      d.copy_id AS "copy!: Uuid",
                      f.id AS "file!: Uuid", f.bytes AS "bytes!: i64", f.subtitles AS "made!: String"
               FROM download_keys k
               JOIN downloads d ON d.id = k.download_id
               JOIN download_files f ON f.id = d.file_id
               JOIN accounts a ON a.id = d.account_id
               LEFT JOIN works w ON w.id = d.work_id
               WHERE k.hash = ?1 AND k.expires > ?2 AND a.disabled = 0 AND f.state = 'ready' AND f.bytes IS NOT NULL
                 AND d.state IN ('ready', 'collecting') AND d.remove = 0
                 AND (?3 IS NULL OR COALESCE(f.attempt, f.id) = ?3)"#,
            hash,
            now,
            attempt
        )
        .fetch_optional(self.db().read())
        .await?;
        Ok(row.and_then(|r| {
            let made = parse_tracks(&r.made);
            Some(Keyed {
                account: r.account,
                id: r.id,
                profile: r.profile,
                work: r.work,
                copy: r.copy,
                title: r.title,
                size: Size::of(&r.size)?,
                path: self.file_path(r.file),
                bytes: u64::try_from(r.bytes).ok()?,
                subtitles: parse_tracks(&r.subtitles).into_iter().filter(|t| made.contains(t)).collect(),
                file: r.file,
                collecting: r.state == "collecting",
                sign_in,
            })
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_keys_hash_is_kept_and_it_names_its_sign_in() {
        let random = "ab".repeat(RANDOM_LENGTH / 2);
        assert_eq!(hash(&random).len(), 32);
        assert_ne!(hash(&random), random.as_bytes()[..32].to_vec());
        assert_eq!(sign_in_of(&random), Ok(None));
        let id = Uuid::from_u128(0x0123_4567);
        let key = format!("{random}{}", id.simple());
        assert_eq!(sign_in_of(&key), Ok(Some(id)));
        for not_one in ["", "ab", &random[1..], &key[1..], &format!("{key}0"), &key.to_uppercase(), &"é".repeat(48)] {
            assert_eq!(sign_in_of(not_one), Err(()), "{not_one}");
        }
    }
}
